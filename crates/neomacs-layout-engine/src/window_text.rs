//! The buffer text of the window being laid out, reused from window to window.

const INITIAL: usize = 64 * 1024;
/// Up to here the storage is kept whatever the windows need.
const ALWAYS_KEPT: usize = 1024 * 1024;
/// Redisplays in a row that need less than a quarter of the storage before it
/// goes back: one window can alternate between a full walk and none.
const SMALL_FRAMES: u32 = 32;

pub(crate) struct WindowText {
    bytes: Vec<u8>,
    largest: usize,
    small_frames: u32,
}

impl WindowText {
    pub(crate) fn new() -> Self {
        Self {
            bytes: Vec::with_capacity(INITIAL),
            largest: 0,
            small_frames: 0,
        }
    }

    pub(crate) fn bytes_mut(&mut self) -> &mut Vec<u8> {
        &mut self.bytes
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.bytes.len()
    }

    pub(crate) fn window_done(&mut self) {
        self.largest = self.largest.max(self.bytes.len());
    }

    pub(crate) fn frame_done(&mut self) {
        let needed = std::mem::take(&mut self.largest);
        if self.bytes.capacity() <= ALWAYS_KEPT || needed > self.bytes.capacity() / 4 {
            self.small_frames = 0;
            return;
        }
        self.small_frames += 1;
        if self.small_frames >= SMALL_FRAMES {
            self.small_frames = 0;
            self.bytes = Vec::with_capacity(needed.max(INITIAL));
        }
    }
}

#[cfg(test)]
#[path = "window_text/tests/window_text_test.rs"]
mod tests;
