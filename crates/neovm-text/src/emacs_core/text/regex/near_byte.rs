//! Skip to a byte that every match has near its start.
//!
//! `\(?:\S-\|^\)[_^]{` can start at every character, so the table of first
//! bytes rejects nothing, yet each match has a `_` or a `^` as its first or
//! second character. A search for it tries the starts next to those bytes and
//! no others.

use std::rc::Rc;

use smallvec::{SmallVec, smallvec};

use super::byte_set_scan::ByteSetTable;
use super::{
    AsciiPreimage, CharSuperset, CompiledPattern, Haystack, PREFILTER_MIN_BUILD_SPAN, RegexOp,
    epsilon_successors, extract_number, one_char_match_superset, opcode_len,
};

/// Most operations looked at before the bytes.
const OPERATION_LIMIT: usize = 256;

/// Most characters outside of loops before the byte.
const DISTANCE_LIMIT: usize = 16;

/// Most bytes to look for; [`ByteSetTable`] scans that many with SIMD.
const BYTE_LIMIT: u32 = 10;

/// Most bytes one charset may contribute.
const CHARSET_LIMIT: u32 = 4;

/// Which starts a match can have, given the first of its bytes in a set.
#[derive(Clone, Debug)]
pub(super) struct NearByte {
    /// Every match takes one of these.
    bytes: ByteSetTable,
    /// The characters, by their first byte, that a loop can take before it.
    looped: [bool; 256],
    /// How many other characters can come before it.
    distance: usize,
}

/// The candidates of one byte, both ends included.
pub(super) struct Starts {
    pub(super) first: usize,
    pub(super) byte: usize,
}

impl NearByte {
    /// The starts from FROM on that the next byte of the set allows. No match
    /// starts between FROM and the first of them.
    pub(super) fn next<H: Haystack + ?Sized>(
        &self,
        text: &H,
        from: usize,
        end: usize,
        multibyte: bool,
    ) -> Option<Starts> {
        if from >= end {
            return None;
        }
        let (near, far) = text.chunks(from, end);
        let byte = match self.bytes.find(near) {
            Some(at) => from + at,
            None => from + near.len() + self.bytes.find(far)?,
        };
        let mut first = byte;
        let mut others = self.distance;
        while first > from {
            let mut lead = first - 1;
            while multibyte && lead > from && (text.byte(lead) & 0xC0) == 0x80 {
                lead -= 1;
            }
            if !self.looped[usize::from(text.byte(lead))] {
                if others == 0 {
                    break;
                }
                others -= 1;
            }
            first = lead;
        }
        Some(Starts { first, byte })
    }
}

/// An operation before the bytes.
struct Operation {
    pc: usize,
    successors: SmallVec<[usize; 2]>,
    /// Characters it takes.
    width: usize,
}

/// What ends the walk along a path: one of `bytes` after `before` characters.
struct Required {
    bytes: u128,
    before: usize,
}

fn rare(byte: u8) -> bool {
    byte.is_ascii_punctuation()
}

fn required(pattern: &CompiledPattern, pc: usize) -> Option<Required> {
    match RegexOp::from_byte(pattern.buffer[pc])? {
        RegexOp::Exactn => {
            let count = usize::from(*pattern.buffer.get(pc + 1)?);
            let literal = pattern.buffer.get(pc + 2..pc + 2 + count)?;
            let at = literal.iter().position(|&byte| rare(byte))?;
            Some(Required {
                bytes: 1 << literal[at],
                before: characters(pattern, &literal[..at]),
            })
        }
        RegexOp::Charset => {
            let set = one_char_match_superset(pattern, pc)?;
            let all_rare = (0..128u8).all(|byte| set.ascii & (1 << byte) == 0 || rare(byte));
            (!set.high && set.ascii.count_ones() <= CHARSET_LIMIT && all_rare).then_some(Required {
                bytes: set.ascii,
                before: 0,
            })
        }
        _ => None,
    }
}

fn characters(pattern: &CompiledPattern, literal: &[u8]) -> usize {
    literal
        .iter()
        .filter(|&&byte| !pattern.multibyte || (byte & 0xC0) != 0x80)
        .count()
}

/// The operation at PC as one that the bytes come after; `None` where a match
/// can end, or when nothing is known about its width.
fn operation(pattern: &CompiledPattern, pc: usize) -> Option<Operation> {
    let bytecode = &pattern.buffer;
    let next = pc + opcode_len(bytecode, pc)?;
    let (successors, width): (SmallVec<[usize; 2]>, usize) = match RegexOp::from_byte(bytecode[pc])?
    {
        RegexOp::Succeed | RegexOp::PosixEnd | RegexOp::Duplicate => return None,
        RegexOp::Exactn => (
            smallvec![next],
            characters(pattern, bytecode.get(pc + 2..next)?),
        ),
        RegexOp::AnyChar
        | RegexOp::Charset
        | RegexOp::CharsetNot
        | RegexOp::SyntaxSpec
        | RegexOp::NotSyntaxSpec
        | RegexOp::SyntaxSpecSet
        | RegexOp::CategorySpec
        | RegexOp::NotCategorySpec => (smallvec![next], 1),
        // Counted: both ways are open, whatever the counter says.
        RegexOp::SucceedN | RegexOp::JumpN => {
            let target = pc as i64 + 3 + i64::from(extract_number(bytecode, pc + 1));
            (smallvec![next, usize::try_from(target).ok()?], 0)
        }
        RegexOp::SetNumberAt => (smallvec![next], 0),
        _ => (epsilon_successors(bytecode, pc), 0),
    };
    Some(Operation {
        pc,
        successors,
        width,
    })
}

fn derive(pattern: &CompiledPattern) -> Option<NearByte> {
    let mut operations: Vec<Operation> = Vec::new();
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut bytes = 0u128;
    let mut open = vec![0];
    while let Some(pc) = open.pop() {
        if operations.iter().any(|known| known.pc == pc) || ends.iter().any(|end| end.0 == pc) {
            continue;
        }
        if pc >= pattern.buffer.len() || operations.len() + ends.len() >= OPERATION_LIMIT {
            return None;
        }
        if let Some(required) = required(pattern, pc) {
            bytes |= required.bytes;
            ends.push((pc, required.before));
        } else {
            let operation = operation(pattern, pc)?;
            open.extend_from_slice(&operation.successors);
            operations.push(operation);
        }
    }

    let successors: Vec<SmallVec<[usize; 2]>> = operations
        .iter()
        .map(|operation| {
            let known = |pc: &usize| operations.iter().position(|known| known.pc == *pc);
            operation.successors.iter().filter_map(known).collect()
        })
        .collect();
    let mut looped = CharSuperset::default();
    for index in 0..operations.len() {
        if operations[index].width == 0 || !returns_to(&successors, index) {
            continue;
        }
        let Operation { pc, .. } = operations[index];
        looped.union(loop_characters(pattern, pc));
        operations[index].width = 0;
    }

    // Only operations outside of loops have a width now, so the longest way
    // to a byte is found after at most one round for each of them.
    let mut longest = vec![0usize; operations.len()];
    let mut changed = true;
    while changed {
        changed = false;
        for (index, operation) in operations.iter().enumerate().rev() {
            let to_end = operation
                .successors
                .iter()
                .filter_map(|pc| ends.iter().find(|end| end.0 == *pc))
                .map(|end| end.1);
            let onwards = successors[index].iter().map(|&next| longest[next]);
            let length = operation.width + to_end.chain(onwards).max().unwrap_or(0);
            if length > longest[index] {
                if length > DISTANCE_LIMIT {
                    return None;
                }
                longest[index] = length;
                changed = true;
            }
        }
    }
    let distance = longest.first().copied()?;
    if distance == 0 && looped.is_empty() {
        return None;
    }
    NearByte::new(pattern, bytes, looped, distance)
}

fn returns_to(successors: &[SmallVec<[usize; 2]>], index: usize) -> bool {
    let mut seen = vec![false; successors.len()];
    let mut open = successors[index].to_vec();
    while let Some(next) = open.pop() {
        if next == index {
            return true;
        }
        if !std::mem::replace(&mut seen[next], true) {
            open.extend_from_slice(&successors[next]);
        }
    }
    false
}

/// Every character of the operation at PC; all there are, when that depends
/// on the syntax table.
fn loop_characters(pattern: &CompiledPattern, pc: usize) -> CharSuperset {
    if pattern.buffer[pc] == RegexOp::Exactn as u8 {
        let mut set = CharSuperset::default();
        let count = usize::from(pattern.buffer[pc + 1]);
        for &byte in &pattern.buffer[pc + 2..pc + 2 + count] {
            set.add_char(u32::from(byte));
        }
        return set;
    }
    one_char_match_superset(pattern, pc).unwrap_or(CharSuperset {
        ascii: u128::MAX,
        high: true,
    })
}

impl NearByte {
    /// The matcher compares translated characters: a byte counts when it or
    /// its translation is in the set.
    fn new(
        pattern: &CompiledPattern,
        bytes: u128,
        looped: CharSuperset,
        distance: usize,
    ) -> Option<Self> {
        let within = |set: u128, byte: u8| {
            let translated = match pattern.translate.as_ref() {
                Some(table) => table.translate_byte(byte),
                None => byte,
            };
            set & (1 << byte) != 0 || (translated < 0x80 && set & (1 << translated) != 0)
        };
        let accept: [bool; 256] =
            std::array::from_fn(|byte| byte < 0x80 && within(bytes, byte as u8));
        if accept.iter().filter(|&&accepted| accepted).count() > BYTE_LIMIT as usize {
            return None;
        }
        Some(Self {
            bytes: ByteSetTable::new(accept),
            looped: std::array::from_fn(|byte| {
                if byte < 0x80 {
                    within(looped.ascii, byte as u8)
                } else {
                    looped.high
                }
            }),
            distance,
        })
    }
}

impl CompiledPattern {
    /// The byte to look for in a forward search over SPAN bytes. `None` when
    /// the table of first bytes finds rare bytes itself, or the pattern has no
    /// such byte. A short search only uses what an earlier one has derived.
    #[inline]
    pub(super) fn near_byte(&self, span: usize) -> Option<Rc<NearByte>> {
        let validity = self.translation_cache_validity();
        let near = match self.near_byte.get_valid(validity) {
            Some(derived) => derived?,
            None if span < PREFILTER_MIN_BUILD_SPAN => return None,
            None => self
                .near_byte
                .get_or_init_valid(validity, || derive_unless_first_byte_is_rare(self))?,
        };
        match self.translate.as_ref() {
            Some(table) if table.ascii_preimage_for_span(span) != AsciiPreimage::AsciiOnly => None,
            _ => Some(near),
        }
    }
}

#[cold]
fn derive_unless_first_byte_is_rare(pattern: &CompiledPattern) -> Option<Rc<NearByte>> {
    let by_first_byte = pattern.fastmap_accurate
        && !pattern.can_be_null
        && (pattern.sparse_ascii_fastmap().is_some() || pattern.literal_prefilter().is_some());
    if by_first_byte {
        return None;
    }
    derive(pattern).map(Rc::new)
}
