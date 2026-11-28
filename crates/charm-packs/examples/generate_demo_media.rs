//! Renders an authentic looping physics demo GIF (`assets/media/hangiee-demo.gif`) and starter
//! collection showcase (`assets/media/starter-showcase.png`) using `charm-physics` and the
//! starter `.charm` packs in `assets/starter-charms/`.

use charm_packs::load_pack_from_dir;
use charm_physics::{AnchorMode, CharmPhysics, GrabTarget, PhysicsConfig};
use glam::Vec2;
use image::{Rgba, RgbaImage};
use std::fs::File;
use std::io::Write;
use std::path::Path;

fn main() {
    let workspace_assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let assets_root = if workspace_assets.is_dir() {
        workspace_assets.as_path()
    } else {
        Path::new("assets")
    };
    let media_dir = assets_root.join("media");
    std::fs::create_dir_all(&media_dir).expect("create assets/media");

    let starter_root = assets_root.join("starter-charms");
    let evil_eye = load_pack_from_dir(&starter_root.join("evil-eye")).expect("load evil-eye");
    let riyaz_logo = load_pack_from_dir(&starter_root.join("riyaz-logo")).expect("load riyaz-logo");
    let pixel_heart =
        load_pack_from_dir(&starter_root.join("pixel-heart")).expect("load pixel-heart");
    let mana_crystal =
        load_pack_from_dir(&starter_root.join("mana-crystal")).expect("load mana-crystal");

    render_showcase_png(
        &media_dir.join("starter-showcase.png"),
        &[&evil_eye, &riyaz_logo, &pixel_heart, &mana_crystal],
    );
    render_demo_gif(
        &media_dir.join("hangiee-demo.gif"),
        &evil_eye.charm_image,
        &mana_crystal.charm_image,
        mana_crystal
            .custom_segment_image
            .as_ref()
            .expect("mana crystal custom link"),
    );
    println!("Generated assets/media/starter-showcase.png and assets/media/hangiee-demo.gif");
}

fn render_showcase_png(out_path: &Path, packs: &[&charm_packs::LoadedCharmPack]) {
    let width = 760u32;
    let height = 260u32;
    let mut canvas = make_desktop_backdrop(width, height);

    let slot_w = width as f32 / packs.len() as f32;
    for (idx, pack) in packs.iter().enumerate() {
        let cx = slot_w * (idx as f32 + 0.5);
        let anchor = Vec2::new(cx, 20.0);
        let hook = anchor + Vec2::new(0.0, 74.0);
        let segs = 5;
        for s in 0..segs {
            let t0 = s as f32 / segs as f32;
            let t1 = (s + 1) as f32 / segs as f32;
            draw_chain_line(
                &mut canvas,
                anchor.lerp(hook, t0),
                anchor.lerp(hook, t1),
                pack.chain_color,
                pack.custom_segment_image.is_some(),
                pack.custom_segment_image.as_ref(),
            );
        }
        draw_clasp(&mut canvas, anchor, pack.chain_color);
        let target_h = 104.0 * pack.manifest.scale.clamp(0.75, 1.15);
        let (iw, ih) = pack.charm_image.dimensions();
        let draw_scale = target_h / ih.max(1) as f32;
        let dw = iw as f32 * draw_scale;
        let dh = ih as f32 * draw_scale;
        let center = Vec2::new(
            hook.x - (pack.manifest.anchor_point.x - 0.5) * dw,
            hook.y - (pack.manifest.anchor_point.y - 0.5) * dh,
        );
        blit_rotated(&mut canvas, &pack.charm_image, center, draw_scale, 0.0);
    }

    canvas.save(out_path).expect("save starter-showcase.png");
}

fn render_demo_gif(
    out_path: &Path,
    evil_eye_img: &RgbaImage,
    crystal_img: &RgbaImage,
    crystal_link: &RgbaImage,
) {
    let width = 520u16;
    let height = 280u16;
    let bg = make_desktop_backdrop(width as u32, height as u32);

    let mut left_phys = CharmPhysics::new(PhysicsConfig {
        anchor: Vec2::new(190.0, 20.0),
        anchor_mode: AnchorMode::TopEdge,
        anchor_y_bounds: Some((20.0, 240.0)),
        link_count: 8,
        link_length: 11.0,
        charm_hook_offset: Vec2::new(0.0, -34.0),
        ..Default::default()
    });
    let mut right_phys = CharmPhysics::new(PhysicsConfig {
        anchor: Vec2::new(325.0, 20.0),
        anchor_mode: AnchorMode::PinAnywhere,
        anchor_y_bounds: Some((20.0, 240.0)),
        link_count: 7,
        link_length: 11.0,
        charm_mass: 0.9,
        damping: 0.986,
        charm_hook_offset: Vec2::new(0.0, -34.0),
        ..Default::default()
    });

    // Simulate grab-and-fling then collision/settle loop cleanly over 72 frames @ 20 fps.
    left_phys.begin_grab(left_phys.charm_center(), GrabTarget::Charm);

    let total_frames = 72usize;
    let mut frames: Vec<Vec<u8>> = Vec::with_capacity(total_frames);
    let dt = 0.05f32;

    for f in 0..total_frames {
        if f < 10 {
            let t = f as f32 / 9.0;
            let grab_target = Vec2::new(190.0 - 78.0 * t, 128.0 - 18.0 * t);
            left_phys.move_grab(grab_target, dt);
        } else if f == 10 {
            left_phys.end_grab();
            left_phys.apply_impulse(Vec2::new(620.0, -40.0));
        }

        let _ = left_phys.step(dt);
        let _ = right_phys.step(dt);

        // Simple collision matching charm-app multi-charm separation
        let c1 = left_phys.charm_center();
        let c2 = right_phys.charm_center();
        let delta = c2 - c1;
        let dist = delta.length();
        let min_dist = 76.0;
        if dist < min_dist {
            let normal = if dist > 1e-3 { delta / dist } else { Vec2::X };
            let push = normal * ((min_dist - dist) * 5.0 + 180.0);
            left_phys.apply_impulse(-push);
            right_phys.apply_impulse(push);
        }

        let mut frame = bg.clone();
        draw_physics_charm(
            &mut frame,
            &left_phys,
            evil_eye_img,
            [0.95, 0.80, 0.34, 1.0],
            None,
        );
        draw_physics_charm(
            &mut frame,
            &right_phys,
            crystal_img,
            [0.48, 0.86, 1.0, 1.0],
            Some(crystal_link),
        );
        frames.push(quantize_frame_666(&frame));
    }

    write_gif89a(out_path, width, height, 5, &frames);
}

fn draw_physics_charm(
    canvas: &mut RgbaImage,
    phys: &CharmPhysics,
    img: &RgbaImage,
    color: [f32; 4],
    custom_link: Option<&RgbaImage>,
) {
    let nodes = phys.nodes();
    for pair in nodes.windows(2) {
        draw_chain_line(
            canvas,
            pair[0],
            pair[1],
            color,
            custom_link.is_some(),
            custom_link,
        );
    }
    draw_clasp(canvas, phys.anchor(), color);
    let draw_scale = 88.0 / img.height().max(1) as f32;
    blit_rotated(canvas, img, phys.charm_center(), draw_scale, phys.angle());
}

fn make_desktop_backdrop(width: u32, height: u32) -> RgbaImage {
    let mut img = RgbaImage::new(width, height);
    for y in 0..height {
        for x in 0..width {
            if y < 20 {
                img.put_pixel(x, y, Rgba([26, 34, 56, 255]));
            } else if y == 20 {
                img.put_pixel(x, y, Rgba([66, 84, 120, 255]));
            } else if x % 32 == 0 || y % 32 == 0 {
                img.put_pixel(x, y, Rgba([21, 30, 52, 255]));
            } else {
                img.put_pixel(x, y, Rgba([15, 22, 42, 255]));
            }
        }
    }
    img
}

fn draw_clasp(canvas: &mut RgbaImage, pos: Vec2, color: [f32; 4]) {
    let r = (color[0] * 255.0) as u8;
    let g = (color[1] * 255.0) as u8;
    let b = (color[2] * 255.0) as u8;
    for dy in -5..=5 {
        for dx in -5..=5 {
            let dist = ((dx * dx + dy * dy) as f32).sqrt();
            if (2.2..=5.0).contains(&dist) {
                blend_px(canvas, pos.x as i32 + dx, pos.y as i32 + dy, [r, g, b, 240]);
            }
        }
    }
}

fn draw_chain_line(
    canvas: &mut RgbaImage,
    a: Vec2,
    b: Vec2,
    color: [f32; 4],
    use_custom: bool,
    custom_img: Option<&RgbaImage>,
) {
    let delta = b - a;
    let len = delta.length();
    if use_custom && let Some(seg) = custom_img {
        let mid = (a + b) * 0.5;
        let angle = delta.y.atan2(delta.x) - std::f32::consts::FRAC_PI_2;
        let scale = (len / seg.height().max(1) as f32).clamp(0.18, 0.65);
        blit_rotated(canvas, seg, mid, scale, angle);
        return;
    }
    let steps = (len as i32).max(2);
    let r = (color[0] * 255.0) as u8;
    let g = (color[1] * 255.0) as u8;
    let bl = (color[2] * 255.0) as u8;
    for s in 0..=steps {
        let p = a + delta * (s as f32 / steps as f32);
        for dy in -1..=1 {
            for dx in -1..=1 {
                blend_px(canvas, p.x as i32 + dx, p.y as i32 + dy, [r, g, bl, 220]);
            }
        }
    }
}

fn blit_rotated(canvas: &mut RgbaImage, src: &RgbaImage, center: Vec2, scale: f32, angle: f32) {
    let (sw, sh) = src.dimensions();
    let half_w = sw as f32 * scale * 0.5;
    let half_h = sh as f32 * scale * 0.5;
    let radius = (half_w * half_w + half_h * half_h).sqrt().ceil() as i32 + 2;
    let cos_a = (-angle).cos();
    let sin_a = (-angle).sin();

    let cx = center.x.round() as i32;
    let cy = center.y.round() as i32;
    for py in (cy - radius)..=(cy + radius) {
        for px in (cx - radius)..=(cx + radius) {
            let rx = px as f32 - center.x;
            let ry = py as f32 - center.y;
            let lx = (rx * cos_a - ry * sin_a) / scale + sw as f32 * 0.5;
            let ly = (rx * sin_a + ry * cos_a) / scale + sh as f32 * 0.5;
            if lx >= 0.0 && ly >= 0.0 && (lx as u32) < sw && (ly as u32) < sh {
                let spx = src.get_pixel(lx as u32, ly as u32).0;
                if spx[3] > 8 {
                    blend_px(canvas, px, py, spx);
                }
            }
        }
    }
}

fn blend_px(canvas: &mut RgbaImage, x: i32, y: i32, src: [u8; 4]) {
    if x < 0 || y < 0 || x as u32 >= canvas.width() || y as u32 >= canvas.height() {
        return;
    }
    let dst = canvas.get_pixel(x as u32, y as u32).0;
    let a = src[3] as f32 / 255.0;
    let out = [
        (src[0] as f32 * a + dst[0] as f32 * (1.0 - a)) as u8,
        (src[1] as f32 * a + dst[1] as f32 * (1.0 - a)) as u8,
        (src[2] as f32 * a + dst[2] as f32 * (1.0 - a)) as u8,
        255,
    ];
    canvas.put_pixel(x as u32, y as u32, Rgba(out));
}

fn quantize_frame_666(img: &RgbaImage) -> Vec<u8> {
    img.pixels()
        .map(|px| match px.0 {
            [15, 22, 42, _] => 216,
            [21, 30, 52, _] => 217,
            [26, 34, 56, _] => 218,
            [66, 84, 120, _] => 219,
            _ => {
                let r = ((px[0] as u16 * 5 + 127) / 255) as u8;
                let g = ((px[1] as u16 * 5 + 127) / 255) as u8;
                let b = ((px[2] as u16 * 5 + 127) / 255) as u8;
                r * 36 + g * 6 + b
            }
        })
        .collect()
}

fn write_gif89a(out_path: &Path, width: u16, height: u16, delay_cs: u16, frames: &[Vec<u8>]) {
    let mut f = File::create(out_path).expect("create gif");
    f.write_all(b"GIF89a").unwrap();
    f.write_all(&width.to_le_bytes()).unwrap();
    f.write_all(&height.to_le_bytes()).unwrap();
    // Global color table present (0x80), 8-bit color res (0x70), size = 2^(7+1)=256 (0x07)
    f.write_all(&[0xF7, 0x00, 0x00]).unwrap();

    // 256-entry RGB palette: 6x6x6 cube (0..215) + exact backdrop theme colors (216..219)
    for i in 0..256u16 {
        let rgb = match i {
            0..=215 => [
                ((i / 36) * 51) as u8,
                (((i / 6) % 6) * 51) as u8,
                ((i % 6) * 51) as u8,
            ],
            216 => [15, 22, 42],
            217 => [21, 30, 52],
            218 => [26, 34, 56],
            219 => [66, 84, 120],
            _ => [0, 0, 0],
        };
        f.write_all(&rgb).unwrap();
    }

    // NETSCAPE2.0 infinite loop application extension
    f.write_all(&[0x21, 0xFF, 0x0B]).unwrap();
    f.write_all(b"NETSCAPE2.0").unwrap();
    f.write_all(&[0x03, 0x01, 0x00, 0x00, 0x00]).unwrap();

    for pixels in frames {
        // Graphic Control Extension
        f.write_all(&[0x21, 0xF9, 0x04, 0x04]).unwrap();
        f.write_all(&delay_cs.to_le_bytes()).unwrap();
        f.write_all(&[0x00, 0x00]).unwrap();

        // Image Descriptor
        f.write_all(&[0x2C, 0, 0, 0, 0]).unwrap();
        f.write_all(&width.to_le_bytes()).unwrap();
        f.write_all(&height.to_le_bytes()).unwrap();
        f.write_all(&[0x00, 0x08]).unwrap(); // No local table; LZW minimum code size = 8

        // Variable-width LZW compression (9-bit to 12-bit codes)
        let mut lzw_bytes = Vec::with_capacity(pixels.len() / 2);
        let mut bit_buf = 0u32;
        let mut bit_len = 0u8;

        let mut push_code = |code: u16, width_bits: u8| {
            bit_buf |= (code as u32) << bit_len;
            bit_len += width_bits;
            while bit_len >= 8 {
                lzw_bytes.push((bit_buf & 0xFF) as u8);
                bit_buf >>= 8;
                bit_len -= 8;
            }
        };

        let mut dict: Vec<[u16; 256]> = vec![[u16::MAX; 256]; 4096];
        let mut next_code = 258u16;
        let mut code_bits = 9u8;

        push_code(256, code_bits); // Clear
        if !pixels.is_empty() {
            let mut prefix = pixels[0] as u16;
            for &k in &pixels[1..] {
                let child = dict[prefix as usize][k as usize];
                if child != u16::MAX {
                    prefix = child;
                } else {
                    push_code(prefix, code_bits);
                    if next_code < 4096 {
                        dict[prefix as usize][k as usize] = next_code;
                        next_code += 1;
                        if next_code > (1u16 << code_bits) && code_bits < 12 {
                            code_bits += 1;
                        }
                    } else {
                        push_code(256, code_bits);
                        for slot in &mut dict[..next_code as usize] {
                            slot.fill(u16::MAX);
                        }
                        next_code = 258;
                        code_bits = 9;
                    }
                    prefix = k as u16;
                }
            }
            push_code(prefix, code_bits);
        }
        push_code(257, code_bits); // End of Information
        if bit_len > 0 {
            lzw_bytes.push((bit_buf & 0xFF) as u8);
        }

        for chunk in lzw_bytes.chunks(255) {
            f.write_all(&[chunk.len() as u8]).unwrap();
            f.write_all(chunk).unwrap();
        }
        f.write_all(&[0x00]).unwrap();
    }

    f.write_all(&[0x3B]).unwrap(); // GIF Trailer
}
