use std::collections::HashMap;

use egui::{
    ClippedPrimitive, Color32, Mesh, Rect, TextureFilter, TextureId, TextureOptions,
    TexturesDelta, epaint::{ImageData, Primitive},
};
use rayon::prelude::*;

use crate::decoder::DecodedFrame;

pub struct PhotoPaintParams<'a> {
    pub frame: &'a DecodedFrame,
    pub view_rect_px: Rect,
    pub img_rect_px: Rect,
    pub rotation_steps: i32,
    pub flip_h: bool,
    pub has_transparency: bool,
    pub checkerboard: bool,
    pub pixels_per_point: f32,
}

struct SoftTexture {
    width: usize,
    height: usize,
    pixels: Vec<u32>, // premultiplied 0xAARRGGBB
    options: TextureOptions,
}

pub struct SoftRenderer {
    textures: HashMap<TextureId, SoftTexture>,
}

impl SoftRenderer {
    pub fn new() -> Self {
        Self {
            textures: HashMap::new(),
        }
    }

    pub fn render(
        &mut self,
        fb: &mut [u32],
        fb_w: usize,
        fb_h: usize,
        clear_col: u32,
        photo: Option<&PhotoPaintParams<'_>>,
        pixels_per_point: f32,
        clipped_primitives: Vec<ClippedPrimitive>,
        textures_delta: TexturesDelta,
    ) {
        self.apply_texture_sets(&textures_delta);

        // 1. Clear backdrop (supports genuine per-pixel alpha in borderless layered mode)
        fb.fill(clear_col);

        // 2. Direct multi-core photo blit (zero 48MB texture upload / clone)
        if let Some(p) = photo {
            blit_photo(fb, fb_w, fb_h, p);
        }

        // 3. Rasterize egui foreground UI
        for ClippedPrimitive {
            clip_rect,
            primitive,
        } in clipped_primitives
        {
            let clip_px = ClipRect::from_egui(clip_rect, pixels_per_point, fb_w, fb_h);
            if clip_px.is_empty() {
                continue;
            }
            if let Primitive::Mesh(mesh) = primitive {
                self.rasterize_mesh(fb, fb_w, &mesh, clip_px, pixels_per_point);
            }
        }

        for id in &textures_delta.free {
            self.textures.remove(id);
        }
    }

    fn apply_texture_sets(&mut self, delta: &TexturesDelta) {
        for (id, deltas) in &delta.set {
            for img_delta in deltas {
                let ImageData::Color(ci) = &img_delta.image;
                let [w, h] = ci.size;
                if w == 0 || h == 0 {
                    continue;
                }

                if let Some([px, py]) = img_delta.pos
                    && let Some(tex) = self.textures.get_mut(id)
                {
                    tex.options = img_delta.options;
                    let max_x = (px + w).min(tex.width);
                    let max_y = (py + h).min(tex.height);
                    for row in py..max_y {
                        let sy = row - py;
                        let src_row = &ci.pixels[sy * w..sy * w + (max_x - px)];
                        let dst_row = &mut tex.pixels[row * tex.width + px..row * tex.width + max_x];
                        for (d, &s) in dst_row.iter_mut().zip(src_row.iter()) {
                            *d = color32_to_pbgra(s);
                        }
                    }
                } else {
                    let pixels: Vec<u32> = ci.pixels.iter().copied().map(color32_to_pbgra).collect();
                    self.textures.insert(
                        *id,
                        SoftTexture {
                            width: w,
                            height: h,
                            pixels,
                            options: img_delta.options,
                        },
                    );
                }
            }
        }
    }

    fn rasterize_mesh(
        &self,
        fb: &mut [u32],
        fb_w: usize,
        mesh: &Mesh,
        clip: ClipRect,
        ppp: f32,
    ) {
        let Some(tex) = self.textures.get(&mesh.texture_id) else {
            return;
        };
        if tex.width == 0 || tex.height == 0 {
            return;
        }

        // Fast scanline path for axis-aligned textured/solid quads (covers buttons, frames, glyphs, thumbnails)
        let mut idx = 0usize;
        while idx + 2 < mesh.indices.len() {
            if idx + 5 < mesh.indices.len()
                && let Some(()) =
                    try_rasterize_aa_quad(fb, fb_w, mesh, idx, tex, clip, ppp)
            {
                idx += 6;
                continue;
            }

            let i0 = mesh.indices[idx] as usize;
            let i1 = mesh.indices[idx + 1] as usize;
            let i2 = mesh.indices[idx + 2] as usize;
            idx += 3;

            if i0 >= mesh.vertices.len() || i1 >= mesh.vertices.len() || i2 >= mesh.vertices.len() {
                continue;
            }
            rasterize_triangle(
                fb,
                fb_w,
                &mesh.vertices[i0],
                &mesh.vertices[i1],
                &mesh.vertices[i2],
                tex,
                clip,
                ppp,
            );
        }
    }
}

#[derive(Clone, Copy)]
struct ClipRect {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl ClipRect {
    fn from_egui(rect: Rect, ppp: f32, fb_w: usize, fb_h: usize) -> Self {
        let x0 = (rect.min.x * ppp).floor().max(0.0) as i32;
        let y0 = (rect.min.y * ppp).floor().max(0.0) as i32;
        let x1 = (rect.max.x * ppp).ceil().min(fb_w as f32) as i32;
        let y1 = (rect.max.y * ppp).ceil().min(fb_h as f32) as i32;
        Self { x0, y0, x1, y1 }
    }

    fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
}

fn blit_photo(fb: &mut [u32], fb_w: usize, fb_h: usize, p: &PhotoPaintParams<'_>) {
    let view = p.view_rect_px;
    let img = p.img_rect_px;
    if view.width() <= 0.0 || view.height() <= 0.0 || img.width() <= 0.0 || img.height() <= 0.0 {
        return;
    }

    let view_clip = ClipRect {
        x0: view.min.x.floor().max(0.0) as i32,
        y0: view.min.y.floor().max(0.0) as i32,
        x1: view.max.x.ceil().min(fb_w as f32) as i32,
        y1: view.max.y.ceil().min(fb_h as f32) as i32,
    };
    if view_clip.is_empty() {
        return;
    }

    let ppp = p.pixels_per_point;

    // Picasa-style soft drop shadow around photo
    if img.width() > 16.0 && img.height() > 16.0 {
        fill_rect_blend(
            fb,
            fb_w,
            view_clip,
            img.expand(10.0 * ppp).translate(egui::vec2(0.0, 6.0 * ppp)),
            0x3700_0000, // alpha ~55 premultiplied black
        );
        fill_rect_blend(
            fb,
            fb_w,
            view_clip,
            img.expand(4.0 * ppp).translate(egui::vec2(0.0, 2.0 * ppp)),
            0x5A00_0000, // alpha ~90 premultiplied black
        );
    }

    let x0 = (img.min.x.round() as i32).max(view_clip.x0);
    let y0 = (img.min.y.round() as i32).max(view_clip.y0);
    let x1 = (img.max.x.round() as i32).min(view_clip.x1);
    let y1 = (img.max.y.round() as i32).min(view_clip.y1);
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    // Optional checkerboard behind transparent images
    if p.checkerboard {
        draw_checkerboard_fb(fb, fb_w, x0, y0, x1, y1, (14.0 * ppp).round().max(6.0) as i32);
    }

    let rot = p.rotation_steps.rem_euclid(4);
    let (src_w, src_h, src): (usize, usize, &[u32]) = {
        let f = p.frame;
        if f.mip_width > 0 && !f.mip_pbgra.is_empty() {
            let eff_mip_w = if rot % 2 == 0 {
                f.mip_width as f32
            } else {
                f.mip_height as f32
            };
            if eff_mip_w >= img.width() * 0.95 {
                (f.mip_width as usize, f.mip_height as usize, &f.mip_pbgra)
            } else {
                (f.width as usize, f.height as usize, &f.pbgra)
            }
        } else {
            (f.width as usize, f.height as usize, &f.pbgra)
        }
    };

    if src_w == 0 || src_h == 0 || src.len() < src_w * src_h {
        return;
    }

    // Compute affine UV corner vectors matching build_rotated_mesh
    let mut uvs = [
        (0.0f64, 0.0f64),
        (1.0f64, 0.0f64),
        (1.0f64, 1.0f64),
        (0.0f64, 1.0f64),
    ];
    if p.flip_h {
        uvs.swap(0, 1);
        uvs.swap(2, 3);
    }
    for _ in 0..rot {
        uvs = [uvs[3], uvs[0], uvs[1], uvs[2]];
    }

    let img_w = img.width().max(1.0) as f64;
    let img_h = img.height().max(1.0) as f64;
    let swf = src_w as f64;
    let shf = src_h as f64;

    let du_x = ((uvs[1].0 - uvs[0].0) / img_w) * swf;
    let dv_x = ((uvs[1].1 - uvs[0].1) / img_w) * shf;
    let du_y = ((uvs[3].0 - uvs[0].0) / img_h) * swf;
    let dv_y = ((uvs[3].1 - uvs[0].1) / img_h) * shf;

    let nx0 = ((x0 as f64 + 0.5) - img.min.x as f64) / img_w;
    let ny0 = ((y0 as f64 + 0.5) - img.min.y as f64) / img_h;
    let u_start =
        (uvs[0].0 + (uvs[1].0 - uvs[0].0) * nx0 + (uvs[3].0 - uvs[0].0) * ny0) * swf - 0.5;
    let v_start =
        (uvs[0].1 + (uvs[1].1 - uvs[0].1) * nx0 + (uvs[3].1 - uvs[0].1) * ny0) * shf - 0.5;

    let du_dx_fp = (du_x * 65536.0).round() as i64;
    let dv_dx_fp = (dv_x * 65536.0).round() as i64;
    let du_dy_fp = (du_y * 65536.0).round() as i64;
    let dv_dy_fp = (dv_y * 65536.0).round() as i64;
    let u0_fp = (u_start * 65536.0).round() as i64;
    let v0_fp = (v_start * 65536.0).round() as i64;

    let max_u = (src_w as i64 - 1) << 16;
    let max_v = (src_h as i64 - 1) << 16;
    let transparent = p.has_transparency;

    let rows_slice = &mut fb[(y0 as usize) * fb_w..(y1 as usize) * fb_w];
    let x0u = x0 as usize;
    let x1u = x1 as usize;
    let pixel_count = (y1 - y0) as usize * (x1 - x0) as usize;

    let render_row = |row_idx: usize, row_dst: &mut [u32]| {
        let mut u = u0_fp + (row_idx as i64) * du_dy_fp;
        let mut v = v0_fp + (row_idx as i64) * dv_dy_fp;
        let dst = &mut row_dst[x0u..x1u];

        if !transparent {
            for d in dst.iter_mut() {
                let uc = u.clamp(0, max_u);
                let vc = v.clamp(0, max_v);
                *d = sample_bilerp_pbgra(src, src_w, src_h, uc, vc);
                u += du_dx_fp;
                v += dv_dx_fp;
            }
        } else {
            for d in dst.iter_mut() {
                let uc = u.clamp(0, max_u);
                let vc = v.clamp(0, max_v);
                let px = sample_bilerp_pbgra(src, src_w, src_h, uc, vc);
                *d = blend_pbgra_over(*d, px);
                u += du_dx_fp;
                v += dv_dx_fp;
            }
        }
    };

    if pixel_count >= 180_000 {
        rows_slice
            .par_chunks_mut(fb_w)
            .enumerate()
            .for_each(|(row_idx, row_dst)| render_row(row_idx, row_dst));
    } else {
        for (row_idx, row_dst) in rows_slice.chunks_mut(fb_w).enumerate() {
            render_row(row_idx, row_dst);
        }
    }
}

fn fill_rect_blend(fb: &mut [u32], fb_w: usize, clip: ClipRect, rect: Rect, col: u32) {
    let x0 = (rect.min.x.round() as i32).max(clip.x0);
    let y0 = (rect.min.y.round() as i32).max(clip.y0);
    let x1 = (rect.max.x.round() as i32).min(clip.x1);
    let y1 = (rect.max.y.round() as i32).min(clip.y1);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for y in y0..y1 {
        let row = &mut fb[(y as usize) * fb_w + (x0 as usize)..(y as usize) * fb_w + (x1 as usize)];
        for d in row.iter_mut() {
            *d = blend_pbgra_over(*d, col);
        }
    }
}

fn draw_checkerboard_fb(
    fb: &mut [u32],
    fb_w: usize,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    tile: i32,
) {
    let c1: u32 = 0xFF1A_1D25;
    let c2: u32 = 0xFF24_2832;
    let tile = tile.max(4);
    for y in y0..y1 {
        let ty = (y - y0) / tile;
        let row = &mut fb[(y as usize) * fb_w + (x0 as usize)..(y as usize) * fb_w + (x1 as usize)];
        for (dx, d) in row.iter_mut().enumerate() {
            let tx = (dx as i32) / tile;
            *d = if (tx + ty) & 1 == 0 { c2 } else { c1 };
        }
    }
}

fn try_rasterize_aa_quad(
    fb: &mut [u32],
    fb_w: usize,
    mesh: &Mesh,
    idx: usize,
    tex: &SoftTexture,
    clip: ClipRect,
    ppp: f32,
) -> Option<()> {
    let i = &mesh.indices[idx..idx + 6];
    // Classic egui quad pattern: [a, b, c, a, c, d] or [0,1,2, 2,1,3]
    let mut uniq = [usize::MAX; 4];
    let mut count = 0usize;
    for &vi in i {
        let v = vi as usize;
        if v >= mesh.vertices.len() {
            return None;
        }
        if !uniq[..count].contains(&v) {
            if count == 4 {
                return None;
            }
            uniq[count] = v;
            count += 1;
        }
    }
    if count != 4 {
        return None;
    }

    let verts = [
        mesh.vertices[uniq[0]],
        mesh.vertices[uniq[1]],
        mesh.vertices[uniq[2]],
        mesh.vertices[uniq[3]],
    ];

    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for v in &verts {
        min_x = min_x.min(v.pos.x);
        max_x = max_x.max(v.pos.x);
        min_y = min_y.min(v.pos.y);
        max_y = max_y.max(v.pos.y);
    }
    if max_x <= min_x || max_y <= min_y {
        return Some(());
    }

    // Must be axis-aligned: each corner sits at (min_x|max_x, min_y|max_y)
    let mut tl = None;
    let mut tr = None;
    let mut bl = None;
    let mut br = None;
    let eps = 0.01;
    for v in &verts {
        let is_l = (v.pos.x - min_x).abs() < eps;
        let is_r = (v.pos.x - max_x).abs() < eps;
        let is_t = (v.pos.y - min_y).abs() < eps;
        let is_b = (v.pos.y - max_y).abs() < eps;
        match (is_l, is_r, is_t, is_b) {
            (true, false, true, false) => tl = Some(*v),
            (false, true, true, false) => tr = Some(*v),
            (true, false, false, true) => bl = Some(*v),
            (false, true, false, true) => br = Some(*v),
            _ => return None,
        }
    }

    let (tl, tr, bl, br) = (tl?, tr?, bl?, br?);
    let uniform_col = tl.color == tr.color && tl.color == bl.color && tl.color == br.color;
    let uniform_uv = (tl.uv - tr.uv).length_sq() < 1e-9
        && (tl.uv - bl.uv).length_sq() < 1e-9
        && (tl.uv - br.uv).length_sq() < 1e-9;

    let x0f = min_x * ppp;
    let y0f = min_y * ppp;
    let x1f = max_x * ppp;
    let y1f = max_y * ppp;

    let px0 = ((x0f + 0.5).floor() as i32).max(clip.x0);
    let py0 = ((y0f + 0.5).floor() as i32).max(clip.y0);
    let px1 = ((x1f + 0.5).floor() as i32).min(clip.x1);
    let py1 = ((y1f + 0.5).floor() as i32).min(clip.y1);
    if px0 >= px1 || py0 >= py1 {
        return Some(());
    }

    if uniform_col && uniform_uv {
        let tex_col = sample_texture(tex, tl.uv.x, tl.uv.y);
        let c = modulate_pbgra(tex_col, color32_to_pbgra(tl.color));
        if (c >> 24) == 0 {
            return Some(());
        }
        for y in py0..py1 {
            let row =
                &mut fb[(y as usize) * fb_w + (px0 as usize)..(y as usize) * fb_w + (px1 as usize)];
            if (c >> 24) == 255 {
                row.fill(c);
            } else {
                for d in row.iter_mut() {
                    *d = blend_pbgra_over(*d, c);
                }
            }
        }
        return Some(());
    }

    // Also allow pure axis-aligned UV quad (like glyphs & thumbnails)
    let axis_uv = (tl.uv.y - tr.uv.y).abs() < 1e-6 && (tl.uv.x - bl.uv.x).abs() < 1e-6;
    if !axis_uv {
        return None;
    }

    let inv_w = 1.0 / (x1f - x0f).max(1e-6);
    let inv_h = 1.0 / (y1f - y0f).max(1e-6);
    let du = (tr.uv.x - tl.uv.x) * inv_w;
    let dv = (bl.uv.y - tl.uv.y) * inv_h;
    let col_u32 = color32_to_pbgra(tl.color);

    for y in py0..py1 {
        let fy = (y as f32 + 0.5) - y0f;
        let v = tl.uv.y + dv * fy;
        let row =
            &mut fb[(y as usize) * fb_w + (px0 as usize)..(y as usize) * fb_w + (px1 as usize)];
        let mut u = tl.uv.x + du * ((px0 as f32 + 0.5) - x0f);

        for (dx, d) in row.iter_mut().enumerate() {
            let tex_px = sample_texture(tex, u, v);
            let vc = if uniform_col {
                col_u32
            } else {
                let fx = ((px0 + dx as i32) as f32 + 0.5 - x0f) * inv_w;
                let fy_n = fy * inv_h;
                bilerp_color32(tl.color, tr.color, bl.color, br.color, fx, fy_n)
            };
            let src = modulate_pbgra(tex_px, vc);
            *d = blend_pbgra_over(*d, src);
            u += du;
        }
    }

    Some(())
}

#[allow(clippy::too_many_arguments)]
fn rasterize_triangle(
    fb: &mut [u32],
    fb_w: usize,
    v0: &egui::epaint::Vertex,
    v1: &egui::epaint::Vertex,
    v2: &egui::epaint::Vertex,
    tex: &SoftTexture,
    clip: ClipRect,
    ppp: f32,
) {
    // 28.4 fixed-point vertex coordinates at pixel centers shifted by -0.5 -> pixel centers align at +8
    let x0 = (v0.pos.x * ppp * 16.0).round() as i64;
    let y0 = (v0.pos.y * ppp * 16.0).round() as i64;
    let mut x1 = (v1.pos.x * ppp * 16.0).round() as i64;
    let mut y1 = (v1.pos.y * ppp * 16.0).round() as i64;
    let mut x2 = (v2.pos.x * ppp * 16.0).round() as i64;
    let mut y2 = (v2.pos.y * ppp * 16.0).round() as i64;

    let p0 = *v0;
    let mut p1 = *v1;
    let mut p2 = *v2;

    // Orient triangle consistently so area > 0
    let mut area = (x1 - x0) * (y2 - y0) - (y1 - y0) * (x2 - x0);
    if area == 0 {
        return;
    }
    if area < 0 {
        std::mem::swap(&mut x1, &mut x2);
        std::mem::swap(&mut y1, &mut y2);
        std::mem::swap(&mut p1, &mut p2);
        area = -area;
    }

    let min_x = (((x0.min(x1).min(x2) - 8) >> 4) as i32).max(clip.x0);
    let max_x = (((x0.max(x1).max(x2) + 15) >> 4) as i32).min(clip.x1);
    let min_y = (((y0.min(y1).min(y2) - 8) >> 4) as i32).max(clip.y0);
    let max_y = (((y0.max(y1).max(y2) + 15) >> 4) as i32).min(clip.y1);
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    let is_top_left = |ax: i64, ay: i64, bx: i64, by: i64| -> i64 {
        let dy = by - ay;
        let dx = bx - ax;
        if dy < 0 || (dy == 0 && dx > 0) { 0 } else { -1 }
    };

    let bias0 = is_top_left(x1, y1, x2, y2);
    let bias1 = is_top_left(x2, y2, x0, y0);
    let bias2 = is_top_left(x0, y0, x1, y1);

    let a12 = y1 - y2;
    let b12 = x2 - x1;
    let a20 = y2 - y0;
    let b20 = x0 - x2;
    let a01 = y0 - y1;
    let b01 = x1 - x0;

    let start_x = (min_x as i64) * 16 + 8;
    let start_y = (min_y as i64) * 16 + 8;

    let mut w0_row = (x2 - x1) * (start_y - y1) - (y2 - y1) * (start_x - x1) + bias0;
    let mut w1_row = (x0 - x2) * (start_y - y2) - (y0 - y2) * (start_x - x2) + bias1;
    let mut w2_row = (x1 - x0) * (start_y - y0) - (y1 - y0) * (start_x - x0) + bias2;

    let step_x0 = -a12 * 16; // edge12 dx
    let step_x1 = -a20 * 16;
    let step_x2 = -a01 * 16;
    // Wait: double check partial derivatives for edge (bx - ax)*(py - ay) - (by - ay)*(px - ax):
    // d/dpx = -(by - ay) = ay - by! For (x1,y1)->(x2,y2): ay - by = y1 - y2 = a12!
    let dx0 = (y1 - y2) * 16;
    let dx1 = (y2 - y0) * 16;
    let dx2 = (y0 - y1) * 16;
    let dy0 = (x2 - x1) * 16;
    let dy1 = (x0 - x2) * 16;
    let dy2 = (x1 - x0) * 16;
    let _ = (b12, b20, b01, step_x0, step_x1, step_x2);

    let inv_area = 1.0 / (area as f32);
    let uniform_col = p0.color == p1.color && p0.color == p2.color;
    let uniform_uv = (p0.uv - p1.uv).length_sq() < 1e-9 && (p0.uv - p2.uv).length_sq() < 1e-9;
    let solid_tex_c = if uniform_col && uniform_uv {
        let t = sample_texture(tex, p0.uv.x, p0.uv.y);
        Some(modulate_pbgra(t, color32_to_pbgra(p0.color)))
    } else {
        None
    };

    if let Some(0) = solid_tex_c.map(|c| c >> 24) {
        return;
    }

    let c0 = p0.color.to_array();
    let c1 = p1.color.to_array();
    let c2 = p2.color.to_array();
    let col0_u32 = color32_to_pbgra(p0.color);

    for y in min_y..max_y {
        let mut w0 = w0_row;
        let mut w1 = w1_row;
        let mut w2 = w2_row;
        let row = &mut fb[(y as usize) * fb_w + (min_x as usize)..(y as usize) * fb_w + (max_x as usize)];

        for d in row.iter_mut() {
            if (w0 | w1 | w2) >= 0 {
                if let Some(c) = solid_tex_c {
                    *d = blend_pbgra_over(*d, c);
                } else {
                    let b0 = (w0 - bias0).max(0) as f32 * inv_area;
                    let b1 = (w1 - bias1).max(0) as f32 * inv_area;
                    let b2 = (1.0 - b0 - b1).max(0.0);

                    let tex_px = if uniform_uv {
                        sample_texture(tex, p0.uv.x, p0.uv.y)
                    } else {
                        let u = p0.uv.x * b0 + p1.uv.x * b1 + p2.uv.x * b2;
                        let v = p0.uv.y * b0 + p1.uv.y * b1 + p2.uv.y * b2;
                        sample_texture(tex, u, v)
                    };

                    let vc = if uniform_col {
                        col0_u32
                    } else {
                        let r = (c0[0] as f32 * b0 + c1[0] as f32 * b1 + c2[0] as f32 * b2 + 0.5)
                            .clamp(0.0, 255.0) as u32;
                        let g = (c0[1] as f32 * b0 + c1[1] as f32 * b1 + c2[1] as f32 * b2 + 0.5)
                            .clamp(0.0, 255.0) as u32;
                        let b = (c0[2] as f32 * b0 + c1[2] as f32 * b1 + c2[2] as f32 * b2 + 0.5)
                            .clamp(0.0, 255.0) as u32;
                        let a = (c0[3] as f32 * b0 + c1[3] as f32 * b1 + c2[3] as f32 * b2 + 0.5)
                            .clamp(0.0, 255.0) as u32;
                        (a << 24) | (r << 16) | (g << 8) | b
                    };

                    let src = modulate_pbgra(tex_px, vc);
                    *d = blend_pbgra_over(*d, src);
                }
            }
            w0 += dx0;
            w1 += dx1;
            w2 += dx2;
        }
        w0_row += dy0;
        w1_row += dy1;
        w2_row += dy2;
    }
}

#[inline(always)]
fn sample_texture(tex: &SoftTexture, u: f32, v: f32) -> u32 {
    let w = tex.width;
    let h = tex.height;
    let uc = u.clamp(0.0, 1.0);
    let vc = v.clamp(0.0, 1.0);

    if tex.options.magnification == TextureFilter::Nearest && tex.options.minification == TextureFilter::Nearest {
        let sx = ((uc * w as f32) as usize).min(w - 1);
        let sy = ((vc * h as f32) as usize).min(h - 1);
        return tex.pixels[sy * w + sx];
    }

    let x = (uc * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
    let y = (vc * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
    let u_fp = (x * 65536.0) as i64;
    let v_fp = (y * 65536.0) as i64;
    sample_bilerp_pbgra(&tex.pixels, w, h, u_fp, v_fp)
}

#[inline(always)]
fn sample_bilerp_pbgra(src: &[u32], w: usize, h: usize, u_fp: i64, v_fp: i64) -> u32 {
    let x0 = (u_fp >> 16) as usize;
    let y0 = (v_fp >> 16) as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);

    let fx = ((u_fp >> 8) & 0xFF) as u32;
    let fy = ((v_fp >> 8) & 0xFF) as u32;
    if fx == 0 && fy == 0 {
        return src[y0 * w + x0];
    }

    let ifx = 256 - fx;
    let ify = 256 - fy;

    let row0 = y0 * w;
    let row1 = y1 * w;
    let p00 = src[row0 + x0];
    let p10 = src[row0 + x1];
    let p01 = src[row1 + x0];
    let p11 = src[row1 + x1];

    let w00 = (ifx * ify) >> 8;
    let w10 = (fx * ify) >> 8;
    let w01 = (ifx * fy) >> 8;
    let w11 = 256 - w00 - w10 - w01;

    // Weights sum to 256, so 255*256 = 0xFF00 (no bleed into bit 16, zero u32 overflow).
    let rb00 = p00 & 0x00FF_00FF;
    let rb10 = p10 & 0x00FF_00FF;
    let rb01 = p01 & 0x00FF_00FF;
    let rb11 = p11 & 0x00FF_00FF;
    let rb = ((rb00 * w00 + rb10 * w10 + rb01 * w01 + rb11 * w11) >> 8) & 0x00FF_00FF;

    let ag00 = (p00 >> 8) & 0x00FF_00FF;
    let ag10 = (p10 >> 8) & 0x00FF_00FF;
    let ag01 = (p01 >> 8) & 0x00FF_00FF;
    let ag11 = (p11 >> 8) & 0x00FF_00FF;
    let ag = ((ag00 * w00 + ag10 * w10 + ag01 * w01 + ag11 * w11) >> 8) & 0x00FF_00FF;

    rb | (ag << 8)
}

#[inline(always)]
pub fn color32_to_pbgra(c: Color32) -> u32 {
    let [r, g, b, a] = c.to_array();
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

#[inline(always)]
fn bilerp_color32(tl: Color32, tr: Color32, bl: Color32, br: Color32, fx: f32, fy: f32) -> u32 {
    let fx = fx.clamp(0.0, 1.0);
    let fy = fy.clamp(0.0, 1.0);
    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;
    let [r0, g0, b0, a0] = tl.to_array();
    let [r1, g1, b1, a1] = tr.to_array();
    let [r2, g2, b2, a2] = bl.to_array();
    let [r3, g3, b3, a3] = br.to_array();
    let r = (r0 as f32 * w00 + r1 as f32 * w10 + r2 as f32 * w01 + r3 as f32 * w11 + 0.5) as u32;
    let g = (g0 as f32 * w00 + g1 as f32 * w10 + g2 as f32 * w01 + g3 as f32 * w11 + 0.5) as u32;
    let b = (b0 as f32 * w00 + b1 as f32 * w10 + b2 as f32 * w01 + b3 as f32 * w11 + 0.5) as u32;
    let a = (a0 as f32 * w00 + a1 as f32 * w10 + a2 as f32 * w01 + a3 as f32 * w11 + 0.5) as u32;
    (a << 24) | (r << 16) | (g << 8) | b
}

#[inline(always)]
fn modulate_pbgra(tex: u32, col: u32) -> u32 {
    if col == 0xFFFF_FFFF {
        return tex;
    }
    if tex == 0xFFFF_FFFF {
        return col;
    }
    if (col >> 24) == 0 || (tex >> 24) == 0 {
        return 0;
    }
    let b = ((tex & 0xFF) * (col & 0xFF) + 127) / 255;
    let g = (((tex >> 8) & 0xFF) * ((col >> 8) & 0xFF) + 127) / 255;
    let r = (((tex >> 16) & 0xFF) * ((col >> 16) & 0xFF) + 127) / 255;
    let a = (((tex >> 24) & 0xFF) * ((col >> 24) & 0xFF) + 127) / 255;
    (a << 24) | (r << 16) | (g << 8) | b
}

#[inline(always)]
fn blend_pbgra_over(dst: u32, src: u32) -> u32 {
    let sa = src >> 24;
    if sa == 255 {
        return src;
    }
    if sa == 0 {
        return dst;
    }
    let inv_a = 255 - sa;
    let d_rb = (dst & 0x00FF_00FF) * inv_a + 0x0080_0080;
    let d_rb = ((d_rb + ((d_rb >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
    let d_ag = ((dst >> 8) & 0x00FF_00FF) * inv_a + 0x0080_0080;
    let d_ag = ((d_ag + ((d_ag >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;

    let rb_sum = (src & 0x00FF_00FF) + d_rb;
    let ag_sum = ((src >> 8) & 0x00FF_00FF) + d_ag;

    let rb = (rb_sum | (((rb_sum >> 8) & 0x0001_0001) * 255)) & 0x00FF_00FF;
    let ag = (ag_sum | (((ag_sum >> 8) & 0x0001_0001) * 255)) & 0x00FF_00FF;
    rb | (ag << 8)
}
