//! One-shot generator for Hangiee's copyright-safe starter `.charm` packs and default chain textures.

use charm_packs::pack::{
    CharmManifest, DropShadowValue, ManifestAnchorPoint, ManifestChain, ManifestPhysics,
    ManifestSound, ManifestVisuals,
};
use charm_render::generate_starter_evil_eye_charm;
use glam::Vec2;
use image::RgbaImage;
use std::path::Path;

fn blend_over(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
    let out_a = src[3] + dst[3] * (1.0 - src[3]);
    if out_a <= 1e-6 {
        return [0.0; 4];
    }
    let r = (src[0] * src[3] + dst[0] * dst[3] * (1.0 - src[3])) / out_a;
    let g = (src[1] * src[3] + dst[1] * dst[3] * (1.0 - src[3])) / out_a;
    let b = (src[2] * src[3] + dst[2] * dst[3] * (1.0 - src[3])) / out_a;
    [r, g, b, out_a]
}

fn put_rgba(img: &mut RgbaImage, x: u32, y: u32, c: [f32; 4]) {
    img.put_pixel(
        x,
        y,
        image::Rgba([
            (c[0].clamp(0.0, 1.0) * 255.0) as u8,
            (c[1].clamp(0.0, 1.0) * 255.0) as u8,
            (c[2].clamp(0.0, 1.0) * 255.0) as u8,
            (c[3].clamp(0.0, 1.0) * 255.0) as u8,
        ]),
    );
}

fn generate_riyaz_logo_charm() -> RgbaImage {
    let size = 192u32;
    let mut img = RgbaImage::new(size, size);
    let cx = 96.0f32;
    let cy = 108.0f32;

    for y in 0..size {
        for x in 0..size {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let mut c = [0.0f32; 4];

            // Top gold keyring
            let ring_d = (p.distance(Vec2::new(cx, cy - 68.0)) - 12.0).abs();
            if ring_d < 5.0 {
                let aa = ((5.0 - ring_d) / 1.5).clamp(0.0, 1.0);
                c = blend_over(c, [0.95, 0.77, 0.34, aa]);
            }

            // Rounded hexagonal badge
            let rel = p - Vec2::new(cx, cy);
            let q = Vec2::new(rel.x.abs(), rel.y.abs());
            let hex = (q.x * 0.866025 + q.y * 0.5).max(q.y);
            if hex < 54.0 {
                let aa = (54.0 - hex).clamp(0.0, 1.5) / 1.5;
                let bg = if hex > 47.0 {
                    [0.95, 0.77, 0.34, aa]
                } else {
                    [0.09, 0.12, 0.21, aa]
                };
                c = blend_over(c, bg);

                // Geometric 'R' monogram inside hexagon
                let rx = rel.x;
                let ry = rel.y;
                let stem = (-18.0..=-8.0).contains(&rx) && (-26.0..=26.0).contains(&ry);
                let top_bar = (-18.0..=10.0).contains(&rx) && (-26.0..=-16.0).contains(&ry);
                let mid_bar = (-18.0..=10.0).contains(&rx) && (-4.0..=5.0).contains(&ry);
                let loop_r = (6.0..=18.0).contains(&rx) && (-24.0..=3.0).contains(&ry);
                let leg = (-4.0..=20.0).contains(&rx)
                    && (4.0..=26.0).contains(&ry)
                    && (ry - (rx * 0.95 + 4.0)).abs() <= 6.2;
                if stem || top_bar || mid_bar || loop_r || leg {
                    c = blend_over(c, [0.98, 0.84, 0.44, aa]);
                }
            }

            put_rgba(&mut img, x, y, c);
        }
    }
    img
}

fn generate_pixel_heart_charm() -> RgbaImage {
    let size = 192u32;
    let mut img = RgbaImage::new(size, size);
    #[rustfmt::skip]
    let grid: [&str; 11] = [
        "....OOO....",
        "...O...O...",
        ".OOO...OOO.",
        "ORRRR.RRRRO",
        "ORHHRRRRRRO",
        "ORHRRRRRRRO",
        "ORRRRRRRRRO",
        ".ORRRRRRRO.",
        "..ORRRRRO..",
        "...ORRRO...",
        "....OOO....",
    ];
    let cell = 13u32;
    let ox = (size - 11 * cell) / 2;
    let oy = 26u32;
    for (gy, row) in grid.iter().enumerate() {
        for (gx, ch) in row.chars().enumerate() {
            let color = match ch {
                'O' => [0.16, 0.08, 0.14, 1.0],
                'R' => [0.92, 0.22, 0.36, 1.0],
                'H' => [1.0, 0.72, 0.80, 1.0],
                _ => continue,
            };
            for py in 0..cell {
                for px in 0..cell {
                    put_rgba(
                        &mut img,
                        ox + gx as u32 * cell + px,
                        oy + gy as u32 * cell + py,
                        color,
                    );
                }
            }
        }
    }
    img
}

fn generate_mana_crystal_charm() -> RgbaImage {
    let size = 192u32;
    let mut img = RgbaImage::new(size, size);
    let cx = 96.0f32;
    let cy = 108.0f32;
    for y in 0..size {
        for x in 0..size {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let mut c = [0.0f32; 4];

            let ring_d = (p.distance(Vec2::new(cx, cy - 68.0)) - 11.0).abs();
            if ring_d < 4.5 {
                let aa = ((4.5 - ring_d) / 1.5).clamp(0.0, 1.0);
                c = blend_over(c, [0.78, 0.88, 0.98, aa]);
            }

            let rel = p - Vec2::new(cx, cy);
            let diamond = (rel.x.abs() / 42.0) + (rel.y.abs() / 64.0);
            if diamond < 1.0 {
                let aa = ((1.0 - diamond) * 32.0).clamp(0.0, 1.0);
                let base = if diamond > 0.86 {
                    [0.78, 0.93, 1.0, aa]
                } else if rel.x < 0.0 && rel.y < 0.0 {
                    [0.36, 0.86, 1.0, aa]
                } else if rel.x >= 0.0 && rel.y < 0.0 {
                    [0.16, 0.62, 0.96, aa]
                } else if rel.x < 0.0 {
                    [0.14, 0.48, 0.88, aa]
                } else {
                    [0.08, 0.28, 0.68, aa]
                };
                c = blend_over(c, base);
            }
            put_rgba(&mut img, x, y, c);
        }
    }
    img
}

fn generate_crystal_link_png() -> RgbaImage {
    let w = 48u32;
    let h = 64u32;
    let mut img = RgbaImage::new(w, h);
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    for y in 0..h {
        for x in 0..w {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let rel = p - Vec2::new(cx, cy);
            let d = (rel.x.abs() / 14.0) + (rel.y.abs() / 24.0);
            if d < 1.0 {
                let aa = ((1.0 - d) * 16.0).clamp(0.0, 1.0);
                let col = if d > 0.72 {
                    [0.84, 0.94, 1.0, aa]
                } else {
                    [0.30, 0.76, 0.98, aa]
                };
                put_rgba(&mut img, x, y, col);
            }
        }
    }
    img
}

fn generate_gold_heart_link_png() -> RgbaImage {
    let w = 48u32;
    let h = 64u32;
    let mut img = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let q = Vec2::new((p.x - 24.0).abs(), (p.y - 32.0).abs());
            let ring =
                (Vec2::new((q.x - 2.0).max(0.0), (q.y - 10.0).max(0.0)).length() - 9.0).abs();
            if ring < 4.0 {
                let aa = ((4.0 - ring) / 1.5).clamp(0.0, 1.0);
                put_rgba(&mut img, x, y, [0.96, 0.78, 0.34, aa]);
            }
        }
    }
    img
}

fn generate_neon_bead_link_png() -> RgbaImage {
    let w = 48u32;
    let h = 64u32;
    let mut img = RgbaImage::new(w, h);
    let c = Vec2::new(24.0, 32.0);
    for y in 0..h {
        for x in 0..w {
            let d = Vec2::new(x as f32 + 0.5, y as f32 + 0.5).distance(c);
            if d < 18.0 {
                let aa = ((18.0 - d) / 2.0).clamp(0.0, 1.0);
                let core = (1.0 - d / 18.0).powi(2);
                put_rgba(&mut img, x, y, [0.35 + core * 0.65, 0.92, 1.0, aa]);
            }
        }
    }
    img
}

fn write_pack(
    root: &Path,
    manifest: &CharmManifest,
    charm_img: &RgbaImage,
    link_img: Option<&RgbaImage>,
) {
    let dir = root.join(&manifest.id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("manifest.json"),
        serde_json::to_string_pretty(manifest).unwrap(),
    )
    .unwrap();
    charm_img.save(dir.join(&manifest.charm_image)).unwrap();
    if let (Some(seg), Some(seg_name)) = (link_img, &manifest.default_chain.custom_segment_image) {
        seg.save(dir.join(seg_name)).unwrap();
    }
}

fn main() {
    let root = Path::new("assets");
    let starter = root.join("starter-charms");
    let chains = root.join("chains");
    std::fs::create_dir_all(&starter).unwrap();
    std::fs::create_dir_all(&chains).unwrap();

    // 1. Evil Eye
    write_pack(
        &starter,
        &CharmManifest {
            schema_version: 1,
            id: "evil-eye".to_string(),
            name: "Evil Eye".to_string(),
            author: "Riyaz".to_string(),
            version: "1.0.0".to_string(),
            charm_image: "charm.png".to_string(),
            anchor_point: ManifestAnchorPoint { x: 0.5, y: 0.14 },
            scale: 1.0,
            visuals: ManifestVisuals {
                drop_shadow: DropShadowValue(0.45),
                sheen: 0.25,
            },
            physics: ManifestPhysics::default(),
            default_chain: ManifestChain {
                style: "metal-links".to_string(),
                custom_segment_image: None,
                links: 8,
                thickness: 1.0,
                color: "#FFD166".to_string(),
                clasp: "lobster".to_string(),
            },
            sound: ManifestSound::default(),
        },
        &generate_starter_evil_eye_charm(),
        None,
    );

    // 2. Creator Personal Logo Charm
    write_pack(
        &starter,
        &CharmManifest {
            schema_version: 1,
            id: "riyaz-logo".to_string(),
            name: "Riyaz Emblem".to_string(),
            author: "Riyaz".to_string(),
            version: "1.0.0".to_string(),
            charm_image: "charm.png".to_string(),
            anchor_point: ManifestAnchorPoint { x: 0.5, y: 0.14 },
            scale: 1.0,
            visuals: ManifestVisuals {
                drop_shadow: DropShadowValue(0.45),
                sheen: 0.35,
            },
            physics: ManifestPhysics::default(),
            default_chain: ManifestChain {
                style: "ball-bead".to_string(),
                custom_segment_image: None,
                links: 8,
                thickness: 1.0,
                color: "#F4C454".to_string(),
                clasp: "split-ring".to_string(),
            },
            sound: ManifestSound::default(),
        },
        &generate_riyaz_logo_charm(),
        None,
    );

    // 3. Original Stylized Pixel Heart (gaming-inspired)
    write_pack(
        &starter,
        &CharmManifest {
            schema_version: 1,
            id: "pixel-heart".to_string(),
            name: "Ruby Pixel Heart".to_string(),
            author: "Riyaz".to_string(),
            version: "1.0.0".to_string(),
            charm_image: "charm.png".to_string(),
            anchor_point: ManifestAnchorPoint { x: 0.5, y: 0.16 },
            scale: 0.95,
            visuals: ManifestVisuals {
                drop_shadow: DropShadowValue(0.42),
                sheen: 0.30,
            },
            physics: ManifestPhysics::default(),
            default_chain: ManifestChain {
                style: "ribbon".to_string(),
                custom_segment_image: None,
                links: 7,
                thickness: 1.0,
                color: "#FF6B8B".to_string(),
                clasp: "ribbon-bow".to_string(),
            },
            sound: ManifestSound::default(),
        },
        &generate_pixel_heart_charm(),
        None,
    );

    // 4. Original Stylized Mana Crystal (gaming-inspired, with custom link PNG)
    let crystal_link = generate_crystal_link_png();
    write_pack(
        &starter,
        &CharmManifest {
            schema_version: 1,
            id: "mana-crystal".to_string(),
            name: "Arcane Mana Shard".to_string(),
            author: "Riyaz".to_string(),
            version: "1.0.0".to_string(),
            charm_image: "charm.png".to_string(),
            anchor_point: ManifestAnchorPoint { x: 0.5, y: 0.14 },
            scale: 1.05,
            visuals: ManifestVisuals {
                drop_shadow: DropShadowValue(0.45),
                sheen: 0.55,
            },
            physics: ManifestPhysics::default(),
            default_chain: ManifestChain {
                style: "custom".to_string(),
                custom_segment_image: Some("link.png".to_string()),
                links: 9,
                thickness: 1.0,
                color: "#6BE2FF".to_string(),
                clasp: "magnetic".to_string(),
            },
            sound: ManifestSound::default(),
        },
        &generate_mana_crystal_charm(),
        Some(&crystal_link),
    );

    // Default reusable chain textures in assets/chains/
    crystal_link
        .save(chains.join("arcane-crystal-link.png"))
        .unwrap();
    generate_gold_heart_link_png()
        .save(chains.join("gold-oval-link.png"))
        .unwrap();
    generate_neon_bead_link_png()
        .save(chains.join("neon-bead-link.png"))
        .unwrap();

    println!("Starter .charm packs and chain textures generated in assets/");
}
