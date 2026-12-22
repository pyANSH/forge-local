//! Draws egui's shapes into a picture without a graphics card.

use eframe::egui::epaint::{ClippedPrimitive, Primitive, Vertex};
use eframe::egui::{Color32, TextureId};
use std::collections::HashMap;
use std::path::Path;

/// An RGBA texture as egui uploads it (premultiplied, gamma space).
pub struct Tex {
    pub w: usize,
    pub h: usize,
    pub px: Vec<Color32>,
}

impl Tex {
    /// Bilinear sample at a uv in 0..1, premultiplied 0..1 floats.
    pub fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let x = (u * self.w as f32 - 0.5).clamp(0.0, self.w as f32 - 1.0);
        let y = (v * self.h as f32 - 0.5).clamp(0.0, self.h as f32 - 1.0);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let at = |x: usize, y: usize| self.px[y * self.w + x].to_array().map(|c| c as f32 / 255.0);
        let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
        std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
    }
}

/// The picture being drawn: premultiplied colours in gamma space, blended the way egui's own painters do.
pub struct Canvas {
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
}

/// Sub-pixel steps of the fixed-point positions (exact edge tests: two triangles sharing an edge never both draw it).
const SUB: f32 = 256.0;

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, px: vec![[0.0, 0.0, 0.0, 1.0]; w * h] }
    }

    pub fn draw(&mut self, prims: &[ClippedPrimitive], tex: &HashMap<TextureId, Tex>, ppp: f32) {
        for p in prims {
            let Primitive::Mesh(mesh) = &p.primitive else { continue };
            let Some(t) = tex.get(&mesh.texture_id) else { continue };
            let c = p.clip_rect;
            let clip = [(c.min.x * ppp).round().max(0.0) as i64, (c.min.y * ppp).round().max(0.0) as i64, ((c.max.x * ppp).round() as i64).min(self.w as i64), ((c.max.y * ppp).round() as i64).min(self.h as i64)];
            if clip[0] >= clip[2] || clip[1] >= clip[3] {
                continue;
            }
            for k in mesh.indices.as_chunks::<3>().0 {
                let v = [&mesh.vertices[k[0] as usize], &mesh.vertices[k[1] as usize], &mesh.vertices[k[2] as usize]];
                self.triangle(v, t, clip, ppp);
            }
        }
    }

    pub fn triangle(&mut self, v: [&Vertex; 3], t: &Tex, clip: [i64; 4], ppp: f32) {
        let fix = |x: f32| (x * ppp * SUB).round() as i64;
        let mut p = v.map(|v| (fix(v.pos.x), fix(v.pos.y)));
        let mut v = v;
        let edge = |a: (i64, i64), b: (i64, i64), c: (i64, i64)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        let mut area = edge(p[0], p[1], p[2]);
        if area == 0 {
            return;
        }
        if area < 0 {
            p.swap(1, 2);
            v.swap(1, 2);
            area = -area;
        }
        let s = SUB as i64;
        let x0 = (p.iter().map(|q| q.0).min().unwrap() / s).max(clip[0]);
        let x1 = ((p.iter().map(|q| q.0).max().unwrap() + s - 1) / s).min(clip[2]);
        let y0 = (p.iter().map(|q| q.1).min().unwrap() / s).max(clip[1]);
        let y1 = ((p.iter().map(|q| q.1).max().unwrap() + s - 1) / s).min(clip[3]);
        // A pixel centre exactly on an edge belongs to one side only.
        let owns = |a: (i64, i64), b: (i64, i64)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            dy > 0 || (dy == 0 && dx < 0)
        };
        let edges = [(p[1], p[2]), (p[2], p[0]), (p[0], p[1])];
        let own = edges.map(|(a, b)| owns(a, b));
        let col = v.map(|v| v.color.to_array().map(|c| c as f32 / 255.0));
        let solid = t.w == 1 && t.h == 1;
        for y in y0..y1 {
            for x in x0..x1 {
                let c = (x * s + s / 2, y * s + s / 2);
                let w = edges.map(|(a, b)| edge(a, b, c));
                if (0..3).any(|i| w[i] < 0 || (w[i] == 0 && !own[i])) {
                    continue;
                }
                let b = w.map(|w| w as f32 / area as f32);
                let vc: [f32; 4] = std::array::from_fn(|i| col[0][i] * b[0] + col[1][i] * b[1] + col[2][i] * b[2]);
                let tc = if solid {
                    t.px[0].to_array().map(|c| c as f32 / 255.0)
                } else {
                    let u = v[0].uv.x * b[0] + v[1].uv.x * b[1] + v[2].uv.x * b[2];
                    let vv = v[0].uv.y * b[0] + v[1].uv.y * b[1] + v[2].uv.y * b[2];
                    t.sample(u, vv)
                };
                let src: [f32; 4] = std::array::from_fn(|i| vc[i] * tc[i]);
                let d = &mut self.px[y as usize * self.w + x as usize];
                for i in 0..4 {
                    d[i] = src[i] + d[i] * (1.0 - src[3]);
                }
            }
        }
    }

    pub fn save(&self, path: &Path) {
        let rgb: Vec<u8> = self.px.iter().flat_map(|p| [p[0], p[1], p[2]].map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)).collect();
        let f = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        let mut enc = png::Encoder::new(f, self.w as u32, self.h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&rgb).unwrap();
    }
}

