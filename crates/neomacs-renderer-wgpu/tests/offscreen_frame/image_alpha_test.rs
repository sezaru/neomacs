use super::*;

/// Emacs mixes a half transparent pixel with its background in encoded RGB:
/// black at 50 % over white is the middle grey 127, not the lighter 188 of a
/// mix in linear light.
#[test]
fn half_transparent_image_pixels_are_mixed_like_emacs_does() {
    let Some(mut h) = try_harness() else {
        eprintln!("SKIP: no GPU adapter");
        return;
    };
    for (image_id, image, background, expected) in [
        (703, [0, 0, 0], Color::WHITE, [127, 127, 127]),
        (704, [255, 255, 255], Color::BLACK, [128, 128, 128]),
        (705, [255, 0, 0], Color::WHITE, [255, 127, 127]),
        (706, [255, 0, 0], Color::from_pixel(0x204060), [143, 32, 48]),
    ] {
        let load = test_image_load(image_id);
        let image_id = ImageId::new(image_id);
        let argb = [128, image[0], image[1], image[2]].repeat(64);
        h.renderer.load_image_argb32_with_id(load, &argb, 8, 8, 32);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            h.renderer.process_pending_images();
            if h.renderer.is_image_ready(image_id) {
                break;
            }
            std::thread::yield_now();
        }
        assert!(h.renderer.is_image_ready(image_id), "the image must decode");

        let mut frame = FrameGlyphBuffer::with_size(W as f32, H as f32);
        frame.background = background;
        let face_id = FaceId::new(43);
        let mut face = Face::new(face_id);
        face.background = background;
        frame.faces.insert(face_id, face);
        let place = neomacs_display_protocol::Rect::new(16.0, 16.0, 32.0, 32.0);
        frame.glyphs.push(FrameGlyph::Image {
            window_id: DisplayWindowId::new(1),
            row_role: GlyphRowRole::Text,
            clip_rect: None,
            slot_id: None,
            image_id,
            source_rect: ImageSourceRect::FULL,
            slot_rect: place,
            box_rect: place,
            x: place.x,
            y: place.y,
            width: place.width,
            height: place.height,
            face_id,
            box_vertical_edges: BoxVerticalEdges::Both,
            presentation: neomacs_display_protocol::ImageGlyphPresentation::Texture,
        });
        h.renderer.render_frame_glyphs(
            &h.view,
            &frame,
            &mut h.atlas,
            mapping_for(&frame, W, H),
            false,
            None,
            None,
            None,
            None,
            None,
        );
        let seen = px(&read_back(&h), 32, 32);
        for channel in 0..3 {
            assert!(
                seen[channel].abs_diff(expected[channel]) <= 2,
                "{image:?} over {background:?}: {seen:?} instead of {expected:?}"
            );
        }
    }
}
