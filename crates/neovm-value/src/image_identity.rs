//! Owned catalog identity, shared by image requests and layout freshness.
//! Host-side machinery; this is not a port of GNU's Lisp hash-table keys.
use crate::heap_types::LispString;
use crate::intern::WellKnown;
use crate::value::{HashKey, HashTableTest, Value, list_to_vec};
use rustc_hash::{FxBuildHasher, FxHashMap};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError, Weak};

/// Structural image-spec identity, including decoder-specific properties.
///
/// Lists, vectors and strings are captured explicitly: binary strings must not
/// fall back to pointer identity, and long property lists must not hit the
/// generic equal-key recursion limit. Flat tokens also make hashing, comparison
/// and destruction independent of the Lisp nesting depth.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ImageSpecIdentity(Arc<[Token]>);

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
enum Token {
    Cons,
    Vector(usize),
    String(StringToken),
    Cycle(usize),
    Other(HashKey),
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct StringToken {
    chars: usize,
    bytes: Arc<Vec<u8>>,
}

impl Hash for StringToken {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.chars.hash(state);
        hash_sampled(&self.bytes, state);
    }
}

/// Hash the length and samples of `bytes`, as GNU's `hash_string` does. Image
/// data is long, and every lookup of a displayed image hashes it.
fn hash_sampled<H: Hasher>(bytes: &[u8], state: &mut H) {
    const SAMPLE: usize = 16;
    const SAMPLES: usize = 16;
    state.write_usize(bytes.len());
    if bytes.len() <= SAMPLE * SAMPLES {
        state.write(bytes);
        return;
    }
    let step = (bytes.len() - SAMPLE) / (SAMPLES - 1);
    for index in 0..SAMPLES {
        let start = index * step;
        state.write(&bytes[start..start + SAMPLE]);
    }
}

/// Strings shorter than this are cheaper to copy than to look up.
const SHARED_BYTES_MIN: usize = 1024;

/// The bytes of an image source, one copy for everything that names it.
///
/// Every redisplay of a `:data` image describes it again from the Lisp
/// specification. The copy made the first time is handed out for as long as
/// something holds it and the string still has the same contents.
#[must_use]
pub fn shared_image_bytes(string: &LispString) -> Arc<Vec<u8>> {
    static SHARED: Mutex<FxHashMap<usize, Weak<Vec<u8>>>> =
        Mutex::new(FxHashMap::with_hasher(FxBuildHasher));

    let bytes = string.as_bytes();
    if bytes.len() < SHARED_BYTES_MIN {
        return Arc::new(bytes.to_vec());
    }
    let address = bytes.as_ptr().addr();
    let mut shared = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = shared.get(&address).and_then(Weak::upgrade)
        && known.as_slice() == bytes
    {
        return known;
    }
    let copy = Arc::new(bytes.to_vec());
    shared.retain(|_, known| known.strong_count() > 0);
    shared.insert(address, Arc::downgrade(&copy));
    copy
}

enum Work {
    Visit(Value),
    Leave(usize),
}

/// Animation bookkeeping properties that GNU `filter_image_spec`
/// (`src/image.c:2259-2288`) excludes from image cache identity.
///
/// `image-animate-timeout` mutates `:animate-tardiness` on every tick and
/// `image-animate` stores `:animate-buffer` / `:animate-position`; none of
/// them affect display, and hashing them breaks the image cache on every
/// animation frame (#823).
fn is_animation_bookkeeping_key(key: Value) -> bool {
    let Some(id) = key.as_bare_symbol_id() else {
        return false;
    };
    id == WellKnown::KeywordAnimateBuffer.id()
        || id == WellKnown::KeywordAnimateTardiness.id()
        || id == WellKnown::KeywordAnimatePosition.id()
}

fn push_value_tokens(root: Value, tokens: &mut Vec<Token>) {
    let mut pending = vec![Work::Visit(root)];
    let mut active = FxHashMap::default();
    while let Some(work) = pending.pop() {
        let value = match work {
            Work::Leave(identity) => {
                active.remove(&identity);
                continue;
            }
            Work::Visit(value) => value,
        };
        if let Some(string) = value.as_lisp_string() {
            tokens.push(Token::String(StringToken {
                chars: string.schars(),
                bytes: shared_image_bytes(string),
            }));
        } else if value.is_cons() || value.is_vector() {
            if let Some(&ancestor) = active.get(&value.bits()) {
                tokens.push(Token::Cycle(ancestor));
                continue;
            }
            active.insert(value.bits(), active.len());
            pending.push(Work::Leave(value.bits()));
            if value.is_cons() {
                tokens.push(Token::Cons);
                pending.push(Work::Visit(value.cons_cdr()));
                pending.push(Work::Visit(value.cons_car()));
            } else if let Some(elements) = value.as_vector_data() {
                tokens.push(Token::Vector(elements.len()));
                pending.extend(elements.iter().rev().map(Work::Visit));
            }
        } else {
            tokens.push(Token::Other(value.to_hash_key(&HashTableTest::Equal)));
        }
    }
}

impl ImageSpecIdentity {
    /// Snapshot a proper `(image ...)` specification. String contents follow
    /// GNU `equal`: character count and raw bytes, excluding text properties.
    /// Other Lisp object types keep their existing equal-key semantics.
    ///
    /// Top-level animation bookkeeping pairs (`:animate-buffer`,
    /// `:animate-tardiness`, `:animate-position`) are omitted, matching GNU's
    /// `filter_image_spec` (`src/image.c:2259-2288`).
    #[must_use]
    pub fn from_lisp_spec(spec: &Value) -> Option<Self> {
        let items = list_to_vec(spec)?;
        if items.first()?.as_bare_symbol_name() != Some("image") {
            return None;
        }
        let mut tokens = Vec::new();
        tokens.push(Token::Cons);
        push_value_tokens(items[0], &mut tokens);
        let mut index = 1;
        while index + 1 < items.len() {
            let key = items[index];
            let value = items[index + 1];
            index += 2;
            if is_animation_bookkeeping_key(key) {
                continue;
            }
            tokens.push(Token::Cons);
            push_value_tokens(key, &mut tokens);
            tokens.push(Token::Cons);
            push_value_tokens(value, &mut tokens);
        }
        if index < items.len() {
            tokens.push(Token::Cons);
            push_value_tokens(items[index], &mut tokens);
        }
        tokens.push(Token::Other(Value::NIL.to_hash_key(&HashTableTest::Equal)));
        Some(Self(tokens.into()))
    }
}
