fn main() {
    println!("cargo:rerun-if-changed=../../../web/public/icon.svg");
    println!("cargo:rerun-if-env-changed=TP_RELEASE_VERSION");
    println!("cargo:rerun-if-env-changed=TP_APP_VERSION");
    println!("cargo:rerun-if-env-changed=TP_WRITE_ICON_PATH");

    #[cfg(windows)]
    windows_resources::embed();
}

#[cfg(windows)]
mod windows_resources {
    use std::env;
    use std::fs;
    use std::path::{Path, PathBuf};

    const ICON_SIZES: &[u32] = &[16, 24, 32, 48, 64, 128, 256];

    pub fn embed() {
        let manifest_dir = PathBuf::from(
            env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"),
        );
        let svg_path = manifest_dir.join("../../../web/public/icon.svg");
        let svg_bytes = fs::read(&svg_path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", svg_path.display()));

        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
        let ico_path = out_dir.join("AppIcon.ico");
        let ico_bytes = render_svg_to_ico(&svg_bytes, ICON_SIZES);
        fs::write(&ico_path, &ico_bytes)
            .unwrap_or_else(|err| panic!("failed to write {}: {err}", ico_path.display()));

        if let Ok(extra_path) = env::var("TP_WRITE_ICON_PATH") {
            let trimmed = extra_path.trim();
            if !trimmed.is_empty() {
                let dest = Path::new(trimmed);
                if let Some(parent) = dest.parent()
                    && !parent.as_os_str().is_empty()
                {
                    fs::create_dir_all(parent).unwrap_or_else(|err| {
                        panic!("failed to create dir {}: {err}", parent.display())
                    });
                }
                fs::write(dest, &ico_bytes).unwrap_or_else(|err| {
                    panic!("failed to write {}: {err}", dest.display())
                });
            }
        }

        let raw_version = env::var("TP_RELEASE_VERSION")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                env::var("TP_APP_VERSION")
                    .ok()
                    .filter(|v| !v.trim().is_empty())
            })
            .unwrap_or_else(|| env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".into()));
        let clean_version = raw_version.trim().trim_start_matches('v').to_string();
        let packed_version = pack_windows_version(&clean_version);

        let mut res = winresource::WindowsResource::new();
        res.set_icon(
            ico_path
                .to_str()
                .expect("AppIcon.ico path must be valid UTF-8"),
        );
        res.set("ProductName", "toothpaste");
        res.set("FileDescription", "toothpaste Desktop");
        res.set("OriginalFilename", "tp-desktop.exe");
        res.set("InternalName", "tp-desktop");
        res.set("FileVersion", &clean_version);
        res.set("ProductVersion", &clean_version);
        res.set_version_info(winresource::VersionInfo::FILEVERSION, packed_version);
        res.set_version_info(winresource::VersionInfo::PRODUCTVERSION, packed_version);
        res.compile()
            .expect("failed to compile Windows resource file (icon & version metadata)");
    }

    fn render_svg_to_ico(svg_bytes: &[u8], sizes: &[u32]) -> Vec<u8> {
        let tree = resvg::usvg::Tree::from_data(svg_bytes, &resvg::usvg::Options::default())
            .expect("failed to parse web/public/icon.svg");
        let svg_size = tree.size();
        assert!(
            svg_size.width() > 0.0 && svg_size.height() > 0.0,
            "SVG icon must have non-zero dimensions"
        );

        let mut frames: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());
        for &size in sizes {
            let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size)
                .expect("failed to allocate pixmap for icon size");
            let sx = size as f32 / svg_size.width();
            let sy = size as f32 / svg_size.height();
            resvg::render(
                &tree,
                resvg::tiny_skia::Transform::from_scale(sx, sy),
                &mut pixmap.as_mut(),
            );
            let png = pixmap.encode_png().expect("failed to encode icon PNG");
            frames.push((size, png));
        }

        encode_ico(&frames)
    }

    fn encode_ico(frames: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let count = u16::try_from(frames.len()).expect("too many ICO frames");
        let header_size = 6usize + 16usize * frames.len();
        let total_size = header_size + frames.iter().map(|(_, p)| p.len()).sum::<usize>();
        let mut out = Vec::with_capacity(total_size);

        // ICONDIR header: reserved=0, type=1 (ICO), count=N
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());

        let mut offset = u32::try_from(header_size).expect("ICO header overflow");
        for (size, png) in frames {
            let dim: u8 = if *size >= 256 { 0 } else { *size as u8 };
            let len = u32::try_from(png.len()).expect("ICO frame too large");
            out.push(dim); // bWidth
            out.push(dim); // bHeight
            out.push(0); // bColorCount
            out.push(0); // bReserved
            out.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
            out.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
            out.extend_from_slice(&len.to_le_bytes()); // dwBytesInRes
            out.extend_from_slice(&offset.to_le_bytes()); // dwImageOffset
            offset = offset.checked_add(len).expect("ICO offset overflow");
        }

        for (_, png) in frames {
            out.extend_from_slice(png);
        }

        out
    }

    fn pack_windows_version(version: &str) -> u64 {
        let core = version
            .trim()
            .trim_start_matches('v')
            .split(['-', '+'])
            .next()
            .unwrap_or("0.0.0");
        let mut parts = core.split('.').map(|part| part.parse::<u16>().unwrap_or(0));
        let major = u64::from(parts.next().unwrap_or(0));
        let minor = u64::from(parts.next().unwrap_or(0));
        let patch = u64::from(parts.next().unwrap_or(0));
        let build = u64::from(parts.next().unwrap_or(0));
        (major << 48) | (minor << 32) | (patch << 16) | build
    }
}
