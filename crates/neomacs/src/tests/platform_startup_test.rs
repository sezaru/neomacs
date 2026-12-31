#![expect(clippy::disallowed_methods, reason = "test scratch under tempdir")]

//! Exercise platform policy through Lisp using a real, process-local Fontconfig
//! catalog. This does not pretend to run AppKit or DirectWrite on Linux.

use super::super::super::platform_startup;
use super::*;
use neomacs_display_protocol::{DisplayObservation, GraphicalBackend, GraphicalDisplayIdentity};
use neomacs_display_runtime::font_defaults::GuiFontDefaults;
use neovm_core::emacs_core::display_host::{SystemFontName, SystemFonts};
use std::{fs, path::PathBuf, process::Command};

#[derive(Clone, Copy, Debug, strum::EnumString, strum::AsRefStr)]
enum CatalogCase {
    AllWindowsFamilies,
    MissingCourierNew,
    OnlyFixedsys,
    PortableFallback,
    CocoaNamedDefault,
    DesktopFontInstalled,
    DesktopFontMissing,
    DesktopGenericFont,
}

impl CatalogCase {
    fn families(self) -> &'static [&'static str] {
        match self {
            Self::AllWindowsFamilies => &["Courier New", "Courier", "Fixedsys", "Test Mono"],
            Self::MissingCourierNew => &["Courier", "Fixedsys", "Test Mono"],
            Self::OnlyFixedsys => &["Fixedsys", "Test Mono"],
            Self::PortableFallback
            | Self::CocoaNamedDefault
            | Self::DesktopFontInstalled
            | Self::DesktopFontMissing
            | Self::DesktopGenericFont => &["Test Mono"],
        }
    }

    fn desktop_font(self) -> Option<&'static str> {
        match self {
            Self::DesktopFontInstalled => Some("Test Mono 11"),
            Self::DesktopFontMissing => Some("Missing Mono 11"),
            Self::DesktopGenericFont => Some("Monospace 11"),
            _ => None,
        }
    }
}

#[test]
fn windows_startup_prefers_courier_new_over_other_available_families() {
    check_in_isolated_catalog(CatalogCase::AllWindowsFamilies);
}

#[test]
fn windows_startup_advances_to_courier_when_courier_new_is_missing() {
    check_in_isolated_catalog(CatalogCase::MissingCourierNew);
}

#[test]
fn windows_startup_uses_fixedsys_pixel_size_after_courier_families_fail() {
    check_in_isolated_catalog(CatalogCase::OnlyFixedsys);
}

#[test]
fn windows_startup_retains_neomacs_portable_last_resort() {
    check_in_isolated_catalog(CatalogCase::PortableFallback);
}

#[test]
fn cocoa_named_fixed_pitch_default_uses_twelve_points() {
    check_in_isolated_catalog(CatalogCase::CocoaNamedDefault);
}

#[test]
fn desktop_startup_uses_the_installed_font_at_its_own_size() {
    check_in_isolated_catalog(CatalogCase::DesktopFontInstalled);
}

#[test]
fn desktop_startup_ignores_a_font_that_is_not_installed() {
    check_in_isolated_catalog(CatalogCase::DesktopFontMissing);
}

#[test]
fn desktop_startup_resolves_a_generic_font_name() {
    check_in_isolated_catalog(CatalogCase::DesktopGenericFont);
}

fn check_in_isolated_catalog(case: CatalogCase) {
    let artifact_root =
        neomacs_infra::crate_root!().join("../../target/neomacs-test-font-catalogs");
    fs::create_dir_all(&artifact_root).unwrap();
    let directory = tempfile::Builder::new()
        .prefix(case.as_ref())
        .tempdir_in(artifact_root)
        .unwrap();
    let root = directory.path();
    let fonts = root.join("fonts");
    fs::create_dir_all(&fonts).unwrap();
    let fonts = fonts.canonicalize().unwrap();
    let matched = Command::new("fc-match")
        .env_remove("FONTCONFIG_FILE")
        .args(["-f", "%{file}", "DejaVu Sans Mono"])
        .output()
        .expect("resolve outline test font");
    assert!(matched.status.success());
    let source = PathBuf::from(String::from_utf8(matched.stdout).unwrap());
    assert!(source.is_file(), "outline test font must exist: {source:?}");
    let mut config = format!(
        "<?xml version=\"1.0\"?><!DOCTYPE fontconfig SYSTEM \"urn:fontconfig:fonts.dtd\"><fontconfig><dir>{}</dir>",
        fonts.display(),
    );
    for (index, family) in case.families().iter().enumerate() {
        let font = fonts.join(format!("face-{index}.ttf"));
        fs::copy(&source, &font).unwrap();
        // Use Fontconfig's native scan rules, not a fake selector. Each case
        // has its own catalog and process; global font caches stay untouched.
        config.push_str(&format!(
            "<match target=\"scan\"><test name=\"file\" compare=\"eq\"><string>{}</string></test><edit name=\"family\" mode=\"assign\"><string>{family}</string></edit></match>",
            font.display(),
        ));
    }
    config.push_str("</fontconfig>");
    let config_path = root.join("fonts.conf");
    fs::write(&config_path, config).unwrap();
    let probe = match module_path!().split_once("::") {
        Some((_, rest)) => format!("{rest}::isolated_startup_font_probe"),
        None => "isolated_startup_font_probe".to_owned(),
    };
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", probe.as_str(), "--nocapture"])
        .env("FONTCONFIG_FILE", config_path)
        .env("NEOMACS_TEST_FONT_CATALOG", case.as_ref())
        .output()
        .expect("run isolated startup probe");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{case:?} ({probe}): {stdout}\n{stderr}"
    );
}

#[test]
fn isolated_startup_font_probe() {
    // The catalog env var is the parent's marker: a normal suite run returns
    // here, and the parent re-runs exactly this probe in a child process with
    // its own FONTCONFIG_FILE and catalog (process-local font state).
    let Ok(catalog) = std::env::var("NEOMACS_TEST_FONT_CATALOG") else {
        return;
    };
    let case: CatalogCase = catalog.parse().unwrap();
    let (backend, observation, family, pixels) = match case {
        CatalogCase::AllWindowsFamilies => (
            GraphicalBackend::Windows,
            DisplayObservation::Windows,
            "Courier New",
            13,
        ),
        CatalogCase::MissingCourierNew => (
            GraphicalBackend::Windows,
            DisplayObservation::Windows,
            "Courier",
            13,
        ),
        CatalogCase::OnlyFixedsys => (
            GraphicalBackend::Windows,
            DisplayObservation::Windows,
            "Fixedsys",
            12,
        ),
        CatalogCase::PortableFallback => (
            GraphicalBackend::Windows,
            DisplayObservation::Windows,
            "Test Mono",
            13,
        ),
        CatalogCase::CocoaNamedDefault => (
            GraphicalBackend::Cocoa,
            DisplayObservation::Cocoa,
            "Test Mono",
            12,
        ),
        CatalogCase::DesktopFontInstalled | CatalogCase::DesktopGenericFont => (
            GraphicalBackend::Wayland,
            DisplayObservation::Wayland,
            "Test Mono",
            15,
        ),
        CatalogCase::DesktopFontMissing => (
            GraphicalBackend::Wayland,
            DisplayObservation::Wayland,
            "Test Mono",
            13,
        ),
    };
    let mut eval =
        create_bootstrap_evaluator_cached_with_features(BOOTSTRAP_CORE_FEATURES).unwrap();
    let mut display = bootstrap_gui_display_config(
        Interactivity::Interactive,
        gui_frame_font_scale_from_observation(observation),
        GraphicalDisplayIdentity::anonymous_connection(backend),
    );
    if matches!(case, CatalogCase::CocoaNamedDefault) {
        display.font_defaults = GuiFontDefaults::Cocoa {
            fixed_pitch: SystemFontName::new("Test Mono".to_owned()),
        };
    }
    if let Some(name) = case.desktop_font() {
        display.font_defaults =
            GuiFontDefaults::Desktop(SystemFonts::new(SystemFontName::new(name.to_owned()), None));
    }
    bootstrap_buffers(&mut eval, 960, 640, display);
    assert!(
        eval.eval_str(
            "(string= (frame-parameter nil 'font) (font-xlfd-name (face-attribute 'default :font)))"
        )
        .unwrap()
        .is_truthy(),
        "startup must publish the canonical name of its opened font"
    );
    assert!(
        eval.eval_str("(frame-parameter nil 'font-parameter)")
            .unwrap()
            .is_nil(),
        "default startup without an explicit font request must keep font-parameter nil"
    );
    let actual_family = eval.eval_str("(face-attribute 'default :family)").unwrap();
    assert_eq!(actual_family.as_utf8_str(), Some(family));
    assert_eq!(
        eval.eval_str("(font-get (face-attribute 'default :font) :size)")
            .unwrap()
            .as_int(),
        Some(pixels)
    );
    assert!(eval.eval_str("(font-get-system-font)").unwrap().is_nil());
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn new_threads_get_no_c_library_heap_of_their_own() {
    fn heaps() -> usize {
        let mut text: *mut libc::c_char = std::ptr::null_mut();
        let mut length = 0;
        // SAFETY: the stream owns `text` until it is closed, and `text` holds
        // `length` bytes from then until it is freed.
        let report = unsafe {
            let stream = libc::open_memstream(&raw mut text, &raw mut length);
            assert!(!stream.is_null());
            assert_eq!(libc::malloc_info(0, stream), 0);
            libc::fclose(stream);
            let report = std::slice::from_raw_parts(text.cast::<u8>(), length).to_vec();
            libc::free(text.cast());
            report
        };
        String::from_utf8_lossy(&report)
            .matches("<heap nr=")
            .count()
    }

    platform_startup::share_c_library_heap();
    let before = heaps();
    let threads = 8;
    let allocated = std::sync::Barrier::new(threads + 1);
    let counted = std::sync::Barrier::new(threads + 1);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                // SAFETY: the block is freed once, by the thread that got it.
                let block = unsafe { libc::malloc(4096) };
                allocated.wait();
                counted.wait();
                unsafe { libc::free(block) };
            });
        }
        allocated.wait();
        let during = heaps();
        counted.wait();
        assert!(during <= before, "{before} heaps became {during}");
    });
}

#[cfg(all(
    target_os = "linux",
    any(feature = "platform-allocator", feature = "jemalloc")
))]
#[test]
fn syntax_trees_live_in_the_editors_own_heap() {
    // SAFETY: no other test of this program parses.
    unsafe { crate::startup::platform_startup::keep_syntax_trees_in_jemalloc() };
    let parser = tree_sitter::Parser::new().into_raw();
    let mut block = parser.cast::<libc::c_void>();
    let mut arena = 0_u32;
    let mut length = size_of::<u32>();
    // SAFETY: "arenas.lookup" takes an address and answers with its arena.
    let error = unsafe {
        tikv_jemalloc_sys::mallctl(
            c"arenas.lookup".as_ptr(),
            (&raw mut arena).cast(),
            &raw mut length,
            (&raw mut block).cast(),
            size_of::<*mut libc::c_void>(),
        )
    };
    // SAFETY: the parser came from `into_raw`.
    drop(unsafe { tree_sitter::Parser::from_raw(parser) });
    assert_eq!(error, 0);
}

#[cfg(all(
    target_os = "linux",
    any(feature = "platform-allocator", feature = "jemalloc")
))]
#[test]
fn freed_memory_goes_back_to_the_system_while_nothing_allocates() {
    use tikv_jemalloc_sys::{dallocx, mallctl, mallocx};
    const BYTES: usize = 4 * 1024 * 1024;
    const NO_THREAD_CACHE: i32 = 1 << 8;

    crate::startup::platform_startup::jemalloc_purge_while_idle();
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
    let resident_pages = |block: *mut libc::c_void| {
        let mut pages = vec![0_u8; BYTES.div_ceil(page)];
        // An unmapped range fails with ENOMEM and leaves the zeros.
        unsafe { libc::mincore(block, BYTES, pages.as_mut_ptr()) };
        pages.iter().filter(|&&state| state & 1 != 0).count()
    };
    let block = unsafe {
        let mut arena = 0_u32;
        let mut length = size_of::<u32>();
        let error = mallctl(
            c"arenas.create".as_ptr(),
            (&raw mut arena).cast(),
            &raw mut length,
            std::ptr::null_mut(),
            0,
        );
        assert_eq!(error, 0);
        for (setting, mut milliseconds) in [("dirty", 200_isize), ("muzzy", 0)] {
            let name = std::ffi::CString::new(format!("arena.{arena}.{setting}_decay_ms")).unwrap();
            let error = mallctl(
                name.as_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                (&raw mut milliseconds).cast(),
                size_of::<isize>(),
            );
            assert_eq!(error, 0);
        }
        let flags = (arena as i32 + 1) << 20 | NO_THREAD_CACHE;
        let block = mallocx(BYTES, flags);
        assert!(!block.is_null());
        block.cast::<u8>().write_bytes(1, BYTES);
        assert_eq!(resident_pages(block), BYTES.div_ceil(page));
        dallocx(block, flags);
        block
    };
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while resident_pages(block) > 0 {
        assert!(
            std::time::Instant::now() < limit,
            "{} pages stay",
            resident_pages(block)
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
