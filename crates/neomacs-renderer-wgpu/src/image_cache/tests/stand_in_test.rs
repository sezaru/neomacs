use super::*;
use neomacs_display_protocol::ImageSizeLimit;
use std::io::Cursor;

fn token(image: u32) -> ImageLoadToken {
    ImageLoadToken::new(ImageId::new(image), ImageLoadAttempt::new(1).unwrap())
}

fn png() -> EncodedBytes {
    let mut encoded = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(8, 4, image::Rgba([18, 52, 86, 255]))
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    EncodedBytes::new(encoded.into_inner())
}

struct Cache {
    cache: ImageCache,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl Cache {
    fn new() -> Self {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .expect("a texture needs a real wgpu adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .expect("stand-in test device");
        Self {
            cache: ImageCache::with_decoder(&device, ImageDecoder::new()),
            device,
            queue,
        }
    }

    fn load(&mut self, image: u32, sequence: u64, rotation: ImageRotation, width: u32) {
        self.cache.load_data_with_id(
            token(image),
            png(),
            ImageSizeSpec::new(
                neomacs_display_protocol::AxisSize::Exact(width),
                neomacs_display_protocol::AxisSize::Native,
            ),
            rotation,
            ImageRealization::default(),
            ImageColorContext::default(),
            neomacs_display_protocol::ImageFontContext::Standalone,
            neomacs_display_protocol::ImageColorSymbols::empty(),
            neomacs_display_protocol::PlatformColorMap::empty_arc(),
            ImageMaskPolicy::Preserve,
            ImageAnimationPolicy::disabled(),
            ImageFrameIndex::default(),
            ImageSequenceId::new(sequence).unwrap(),
            crate::SvgResourceContext::Isolated,
            ImageLoadIdentity::unspecified(),
            ImageSizeLimit::UNLIMITED,
        );
    }

    fn finish(&mut self, image: u32) {
        self.cache
            .decoder
            .client()
            .wait_for_terminal(token(image), std::time::Duration::from_secs(5))
            .expect("the decode ends")
            .expect("the image decodes");
        self.cache.process_pending(&self.device, &self.queue);
        assert!(self.cache.is_ready(ImageId::new(image)));
    }

    fn drawn_as(&self, image: u32) -> Option<u32> {
        self.cache
            .drawable(ImageId::new(image))
            .map(|(texture, _)| texture.get())
    }
}

#[test]
fn a_zoomed_picture_is_drawn_from_its_last_texture_until_it_is_ready() {
    let mut cache = Cache::new();
    cache.load(1, 7, ImageRotation::None, 8);
    assert_eq!(cache.drawn_as(1), None);
    cache.finish(1);
    assert_eq!(cache.drawn_as(1), Some(1));

    cache.load(2, 7, ImageRotation::None, 16);
    assert_eq!(cache.drawn_as(2), Some(1));
    cache.load(3, 7, ImageRotation::None, 32);
    assert_eq!(
        cache.drawn_as(3),
        Some(1),
        "only a finished texture stands in"
    );

    cache.finish(2);
    assert_eq!(cache.drawn_as(2), Some(2));
    cache.load(4, 7, ImageRotation::None, 12);
    assert_eq!(cache.drawn_as(4), Some(2), "the last one drawn stands in");
}

#[test]
fn a_different_or_turned_picture_never_stands_in() {
    let mut cache = Cache::new();
    cache.load(1, 7, ImageRotation::None, 8);
    cache.finish(1);

    cache.load(2, 8, ImageRotation::None, 8);
    assert_eq!(cache.drawn_as(2), None);
    cache.load(3, 7, ImageRotation::Quarter, 8);
    assert_eq!(cache.drawn_as(3), None);
}

#[test]
fn a_flushed_picture_stays_drawn_until_its_replacement_is_ready() {
    let mut cache = Cache::new();
    let on_screen = |images: &[u32]| images.iter().copied().map(ImageId::new).collect();
    cache.load(1, 7, ImageRotation::None, 8);
    cache.finish(1);

    cache.cache.flush(ImageId::new(1));
    assert_eq!(cache.cache.memory_usage().total_bytes(), 0);
    cache.cache.synchronize_retained_images(on_screen(&[1]));
    assert_eq!(
        cache.drawn_as(1),
        Some(1),
        "the frame showing it is still up"
    );

    cache.load(2, 7, ImageRotation::None, 16);
    cache.cache.synchronize_retained_images(on_screen(&[2]));
    assert_eq!(cache.drawn_as(2), Some(1));
    assert!(cache.cache.bound(ImageId::new(1)).is_some());

    cache.finish(2);
    assert_eq!(cache.drawn_as(2), Some(2));
    cache.cache.synchronize_retained_images(on_screen(&[2]));
    assert!(cache.cache.bound(ImageId::new(1)).is_none());
}

#[test]
fn a_flushed_picture_that_left_the_screen_is_dropped() {
    let mut cache = Cache::new();
    cache.load(1, 7, ImageRotation::None, 8);
    cache.finish(1);
    cache.cache.flush(ImageId::new(1));
    cache
        .cache
        .synchronize_retained_images(RetainedImageSet::default());
    assert_eq!(cache.drawn_as(1), None);
}
