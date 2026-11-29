//! One-shot generator for Hangiee's copyright-safe starter `.charm` packs and default chain textures.

use charm_packs::pack::{
    CharmManifest, DropShadowValue, ManifestAnchorPoint, ManifestChain, ManifestPhysics,
    ManifestSound, ManifestVisuals,
};
use charm_render::generate_starter_evil_eye_charm;
use glam::Vec2;
use image::RgbaImage;
use std::path::Path;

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

    // Default starter pack: Evil Eye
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
                links: 8,
                thickness: 1.0,
                color: "#FFD166".to_string(),
                clasp: "none".to_string(),
                ..ManifestChain::default()
            },
            sound: ManifestSound::default(),
        },
        &generate_starter_evil_eye_charm(),
        None,
    );

    // Default reusable chain textures in assets/chains/
    let crystal_link = generate_crystal_link_png();
    crystal_link
        .save(chains.join("arcane-crystal-link.png"))
        .unwrap();
    generate_gold_heart_link_png()
        .save(chains.join("gold-oval-link.png"))
        .unwrap();
    generate_neon_bead_link_png()
        .save(chains.join("neon-bead-link.png"))
        .unwrap();

    println!("Starter .charm pack (evil-eye) and chain textures generated in assets/");
}
