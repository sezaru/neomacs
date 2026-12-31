use super::*;

fn frame(text: &mut WindowText, windows: &[usize]) {
    for &length in windows {
        text.bytes_mut().clear();
        text.bytes_mut().resize(length, b'x');
        text.window_done();
    }
    text.frame_done();
}

#[test]
fn the_text_of_a_large_buffer_is_let_go_once_no_window_shows_it() {
    let mut text = WindowText::new();
    for _ in 0..100 {
        frame(&mut text, &[8 * ALWAYS_KEPT, 200]);
    }
    let capacity = text.bytes_mut().capacity();
    assert!(capacity >= 8 * ALWAYS_KEPT);
    for _ in 0..100 {
        for _ in 1..SMALL_FRAMES {
            frame(&mut text, &[5_000, 200]);
        }
        assert_eq!(text.bytes_mut().capacity(), capacity);
        frame(&mut text, &[3 * ALWAYS_KEPT, 200]);
    }
    for _ in 0..SMALL_FRAMES {
        frame(&mut text, &[5_000, 200]);
    }
    assert!(text.bytes_mut().capacity() <= ALWAYS_KEPT);
}

#[test]
fn small_storage_is_kept() {
    let mut text = WindowText::new();
    frame(&mut text, &[ALWAYS_KEPT / 2]);
    let capacity = text.bytes_mut().capacity();
    for _ in 0..3 * SMALL_FRAMES {
        frame(&mut text, &[100]);
    }
    assert_eq!(text.bytes_mut().capacity(), capacity);
}
