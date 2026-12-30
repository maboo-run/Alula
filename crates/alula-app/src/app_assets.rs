use anyhow::{Context, Result, ensure};
use gpui::{AssetSource, SharedString};
use gpui_component_assets::Assets;
use std::borrow::Cow;

pub(super) struct AppAssets;

const CUSTOM_ICONS: &[(&str, &[u8])] = &[
    ("icons/alula-center.svg", include_bytes!("center.svg")),
    ("icons/alula-compare.svg", include_bytes!("compare.svg")),
    (
        "icons/alula-disconnect.svg",
        include_bytes!("disconnect.svg"),
    ),
    ("icons/alula-download.svg", include_bytes!("download.svg")),
    ("icons/alula-edit.svg", include_bytes!("edit.svg")),
    ("icons/alula-image.svg", include_bytes!("image.svg")),
    ("icons/alula-left.svg", include_bytes!("left.svg")),
    ("icons/alula-pin.svg", include_bytes!("pin.svg")),
    ("icons/alula-refresh.svg", include_bytes!("refresh.svg")),
    ("icons/alula-right.svg", include_bytes!("right.svg")),
    ("icons/alula-save.svg", include_bytes!("save.svg")),
    ("icons/alula-server.svg", include_bytes!("server.svg")),
    ("icons/alula-table.svg", include_bytes!("table.svg")),
    ("icons/alula-trash.svg", include_bytes!("trash.svg")),
    ("icons/alula-upload.svg", include_bytes!("upload.svg")),
];

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match CUSTOM_ICONS.iter().find(|(name, _)| *name == path) {
            Some((_, bytes)) => Ok(Some(Cow::Borrowed(bytes))),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut names = Assets.list(path)?;
        names.extend(
            CUSTOM_ICONS
                .iter()
                .filter(|(name, _)| name.starts_with(path))
                .map(|&(name, _)| SharedString::from(name)),
        );
        Ok(names)
    }
}

impl AppAssets {
    // Run in the packaged smoke test too. A development machine may still
    // have the Cargo registry on disk, masking a non-portable debug build.
    pub(super) fn check_icons(&self) -> Result<()> {
        let icons = self.list("icons/")?;
        for required in [
            "icons/plus.svg",
            "icons/close.svg",
            "icons/panel-left.svg",
            "icons/square-terminal.svg",
            "icons/alula-upload.svg",
            "icons/alula-disconnect.svg",
        ] {
            ensure!(
                icons.iter().any(|name| name.as_ref() == required),
                "Missing icon: {required}"
            );
        }
        for path in icons {
            let bytes = self
                .load(&path)?
                .with_context(|| format!("Missing icon: {path}"))?;
            ensure!(
                matches!(bytes, Cow::Borrowed(_)),
                "Icon depends on the build machine: {path}"
            );
            ensure!(!bytes.is_empty(), "Empty icon: {path}");
        }
        Ok(())
    }
}

#[test]
fn every_icon_is_embedded_and_renders_visible_pixels() {
    use resvg::{tiny_skia, usvg};
    AppAssets.check_icons().unwrap();
    let options = usvg::Options::default();
    for path in AppAssets.list("icons/").unwrap() {
        let bytes = AppAssets.load(&path).unwrap().unwrap();
        let tree =
            usvg::Tree::from_data(&bytes, &options).unwrap_or_else(|e| panic!("{path}: {e}"));
        let mut pixels = tiny_skia::Pixmap::new(32, 32).unwrap();
        let scale = 32. / tree.size().width().max(tree.size().height());
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixels.as_mut(),
        );
        assert!(
            pixels.pixels().iter().any(|p| p.alpha() > 0),
            "Invisible icon: {path}"
        );
    }
}
