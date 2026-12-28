//! Batched cockpit and HUD glyphs. Keep homogeneous W for the moving 3D panel.
use crate::{
    hud::{AMBER, CYAN, GREEN},
    text::{
        Key as K, Lang,
        lettering::{self, HEIGHT, WIDTH},
    },
};
use alloc::{format, vec::Vec};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Vertex {
    pub xyw: [f32; 3],
    pub uv: [f32; 2],
    pub color: [u8; 4],
}
type Color = [u8; 4];
fn rect(
    out: &mut Vec<Vertex>,
    transform: impl Fn(f32, f32) -> [f32; 3],
    [x, y, w, h]: [f32; 4],
    [u, v, a, b]: [f32; 4],
    color: Color,
) {
    let points = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]].map(|[i, j]| Vertex {
        xyw: transform(x + w * i, y + h * j),
        uv: [(u + i * a) / WIDTH as f32, (v + j * b) / HEIGHT as f32],
        color,
    });
    for k in [0, 1, 2, 0, 2, 3] {
        out.push(points[k])
    }
}
pub fn print(
    out: &mut Vec<Vertex>,
    lang: Lang,
    text: &str,
    x: f32,
    y: f32,
    em: f32,
    color: Color,
    transform: impl Fn(f32, f32) -> [f32; 3],
) {
    lettering::paint(lang, text, |[dx, dy, w, h], uv| {
        rect(out, &transform, [x + em * dx, y + em * (0.82 + dy), em * w, em * h], uv, color)
    });
}

pub struct Page<'a> {
    pub out: &'a mut Vec<Vertex>,
    pub width: f32,
    pub height: f32,
}
impl Page<'_> {
    pub fn text(&mut self, lang: Lang, text: &str, x: f32, y: f32, em: f32, color: Color) {
        let (w, h) = (self.width, self.height);
        let start = self.out.len();
        let offset = em * 0.066;
        print(self.out, lang, text, x, y, em, [8, 19, 16, 255], |x, y| {
            [(x + offset) * 2. / w - 1., (y + offset) * 2. / h - 1., 1.]
        });
        let end = self.out.len();
        for i in start..end {
            let mut v = self.out[i];
            v.xyw[0] -= 2. * offset / w;
            v.xyw[1] -= 2. * offset / h;
            v.color = color;
            self.out.push(v);
        }
    }
    fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        rect(self.out, |x, y| [x * 2. - 1., y * 2. - 1., 1.], [x, y, w, h], [1., 1., 0., 0.], color);
    }
    fn centre(&mut self, lang: Lang, s: &str, x: f32, y: f32, max: f32, size: f32, c: Color) {
        let em = (self.height * size).min(self.width * max / lettering::width(lang, s).max(1.));
        self.text(lang, s, x * self.width - 0.5 * em * lettering::width(lang, s), y * self.height - em * 0.5, em, c)
    }
    fn globe(&mut self, x: f32, y: f32, c: Color) {
        let r = 0.021;
        for i in -9..=9 {
            let v = i as f32 / 10.;
            let edge = (1. - v * v).sqrt();
            for k in [-1., -0.43, 0.43, 1.] {
                self.fill(x + k * edge * r * self.height / self.width - 0.001, y + v * r - 0.001, 0.002, 0.0032, c)
            }
        }
        for j in [-0.5, 0., 0.5] {
            self.fill(x - 0.011, y + j * r, 0.022, 0.0025, c);
        }
    }
    pub fn menu(&mut self, l: Lang, pad: crate::text::pad::Pad, [cursor, choice, warning, fps]: [u8; 4]) {
        use crate::text::menu::{FrameRate, PICKER, QUIET, RATE_ROW, VOICE_ROW};
        let (fps, voice) = (fps & !QUIET, fps & QUIET == 0);
        let focus = [26, 70, 67, 255];
        let edge = [63, 148, 142, 255];
        self.fill(0., 0., 1., 1., [2, 10, 14, 140]);
        self.fill(0.155, 0.107, 0.69, 0.786, edge);
        self.fill(0.157, 0.11, 0.686, 0.78, [6, 20, 25, 251]);
        self.centre(l, l.get(if cursor < PICKER { K::Pause } else { K::Language }), 0.5, 0.19, 0.52, 0.064, CYAN);
        self.globe(0.21, 0.19, CYAN);
        if cursor < PICKER {
            let language = format!("{}   •   {}", l.get(K::Language), l.get(K::Native));
            for (i, s) in [l.get(K::Resume), &language].into_iter().enumerate() {
                let y = 0.3 + 0.1 * i as f32;
                if i == cursor as usize {
                    self.fill(0.24, y - 0.044, 0.52, 0.088, focus)
                }
                self.centre(l, s, 0.5, y, 0.46, 0.047, if i == cursor as usize { AMBER } else { GREEN });
            }
            let y = 0.5;
            let color = if cursor == RATE_ROW {
                self.fill(0.24, y - 0.044, 0.52, 0.088, focus);
                AMBER
            } else {
                GREEN
            };
            self.centre(l, l.get(K::FrameRate), 0.405, y, 0.28, 0.046, color);
            let rate = l.fmt(K::Fps, &[FrameRate::from_fps(fps).label()]);
            self.centre(l, &rate, 0.65, y, 0.12, 0.046, color);
            // Small triangles in screen space work with every font and script.
            for side in [-1., 1.] {
                for i in 0..7 {
                    let half = 0.016 - i as f32 * 0.002;
                    self.fill(0.65 + side * (0.073 + i as f32 * 0.002), y - half, 0.0025, 2. * half, color);
                }
            }
            // The radio's voice, on or off, as the picture rate is shown.
            let y = 0.6;
            let color = if cursor == VOICE_ROW {
                self.fill(0.24, y - 0.044, 0.52, 0.088, focus);
                AMBER
            } else {
                GREEN
            };
            self.centre(l, l.get(K::RadioVoice), 0.405, y, 0.28, 0.046, color);
            self.centre(l, l.get(if voice { K::VoiceOn } else { K::VoiceOff }), 0.65, y, 0.12, 0.046, color);
            for side in [-1., 1.] {
                for i in 0..7 {
                    let half = 0.016 - i as f32 * 0.002;
                    self.fill(0.65 + side * (0.073 + i as f32 * 0.002), y - half, 0.0025, 2. * half, color);
                }
            }
            self.centre(
                l,
                &l.hint(if warning != 0 { K::Session } else { K::PauseHint }, pad),
                0.5,
                0.7,
                0.6,
                0.035,
                if warning != 0 { AMBER } else { CYAN },
            );
        } else {
            for i in 0..=12 {
                let (lang, s, x, y) = if i == 0 {
                    (l, l.get(K::Auto), 0.5, 0.29)
                } else {
                    let locale = Lang::at(i - 1);
                    (
                        locale,
                        locale.get(K::Native),
                        0.5 + (((i - 1) % 3) as f32 - 1.) * 0.211,
                        0.387 + ((i - 1) / 3) as f32 * 0.1,
                    )
                };
                let selected = cursor == i as u8 + PICKER;
                if selected {
                    self.fill(x - 0.102, y - 0.043, 0.204, 0.086, focus)
                }
                if choice == i as u8 {
                    self.fill(x - 0.05, y + 0.034, 0.10, 0.004, GREEN)
                }
                self.centre(lang, s, x, y, 0.19, 0.044, if selected { AMBER } else { GREEN });
            }
        }
        self.centre(l, &l.hint(K::Choose, pad), 0.5, 0.813, 0.62, 0.035, CYAN);
    }
}
