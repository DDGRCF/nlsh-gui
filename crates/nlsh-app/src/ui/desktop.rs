use winit::window::{Icon, WindowAttributes};

const APP_ID: &str = "io.github.DDGRCF.NlshGui";

fn icon() -> Option<Icon> {
    let bytes = include_bytes!("../../assets/window.png");
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    Icon::from_rgba(pixels, info.width, info.height).ok()
}

pub(super) fn attributes() -> WindowAttributes {
    let attrs = WindowAttributes::default().with_window_icon(icon());
    // winit uses the same application name for Wayland app_id and X11 WM_CLASS.
    #[cfg(target_os = "linux")]
    let attrs =
        winit::platform::wayland::WindowAttributesExtWayland::with_name(attrs, APP_ID, "nlsh-gui");
    attrs
}

#[test]
fn desktop_file_and_window_use_the_same_app_id() {
    let entry = include_str!("../../../../packaging/io.github.DDGRCF.NlshGui.desktop");
    for key in ["Icon", "StartupWMClass"] {
        let field = format!("{key}={APP_ID}");
        assert!(entry.lines().any(|line| line == field));
    }
    assert!(icon().is_some());
}
