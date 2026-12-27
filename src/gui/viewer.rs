//! The internal viewer: pictures, text or hexadecimal.

use crate::i18n::tr;
use eframe::egui::{self, ColorImage, Key, RichText, TextureHandle};
use std::path::Path;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Picture,
    Text,
    Hex,
}

/// What became of the viewer in this frame.
pub enum Shown {
    Open,
    Closed,
    /// The next picture is wanted, or the previous one.
    Step(isize),
}

struct Picture {
    /// Handed to the graphics card when it is first shown.
    pixels: Option<ColorImage>,
    texture: Option<TextureHandle>,
    /// In the file; what is shown may be smaller.
    size: [u32; 2],
    /// Screen pixels per picture pixel; `None` fits it into the window.
    zoom: Option<f32>,
}

const PICTURES: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "jfif"];

pub fn is_picture(name: &str) -> bool {
    let ext = Path::new(name).extension().and_then(|e| e.to_str());
    ext.is_some_and(|e| PICTURES.contains(&e.to_lowercase().as_str()))
}

impl Picture {
    /// `None` when the data is no picture of a known kind.
    fn read(data: &[u8], side: u32) -> Option<Result<Picture, String>> {
        use image::{DynamicImage, ImageDecoder, ImageReader};
        const MEMORY: u64 = 512 << 20;
        let reader = ImageReader::new(std::io::Cursor::new(data))
            .with_guessed_format()
            .ok()?;
        reader.format().filter(|f| f.reading_enabled())?;
        let decode = || -> image::ImageResult<Option<DynamicImage>> {
            let mut decoder = reader.into_decoder()?;
            if decoder.total_bytes() > MEMORY {
                return Ok(None);
            }
            let turned = decoder.orientation()?;
            let mut picture = DynamicImage::from_decoder(decoder)?;
            picture.apply_orientation(turned);
            Ok(Some(picture))
        };
        let picture = match decode() {
            Ok(Some(picture)) => picture,
            Ok(None) => {
                let text = tr(
                    "Gambar ini terlalu besar untuk ditampilkan.",
                    "This picture is too large to show.",
                );
                return Some(Err(text.into()));
            }
            Err(e) => {
                let text = tr("Gambar tidak bisa dibaca", "The picture cannot be read");
                return Some(Err(format!("{text}: {e}")));
            }
        };
        let size = [picture.width(), picture.height()];
        let picture = if size[0].max(size[1]) > side {
            picture.thumbnail(side, side)
        } else {
            picture
        };
        let picture = picture.into_rgba8();
        let shown = [picture.width() as usize, picture.height() as usize];
        Some(Ok(Picture {
            pixels: Some(ColorImage::from_rgba_unmultiplied(shown, &picture)),
            texture: None,
            size,
            zoom: None,
        }))
    }

    fn show(&mut self, ui: &mut egui::Ui) {
        if let Some(pixels) = self.pixels.take() {
            let options = egui::TextureOptions::LINEAR;
            self.texture = Some(ui.ctx().load_texture("viewer", pixels, options));
        }
        let Some(texture) = &self.texture else {
            return;
        };
        let room = ui.available_size();
        let full = egui::vec2(self.size[0] as f32, self.size[1] as f32) / ui.pixels_per_point();
        // Small pictures are not blown up.
        let fit = (room.x / full.x).min(room.y / full.y).clamp(0.001, 1.0);
        let wheel = ui.input(|i| i.zoom_delta());
        let steps = ui.input(|i| {
            let count = |k| i.num_presses(k) as i32;
            count(Key::Plus) + count(Key::Equals) - count(Key::Minus)
        });
        if wheel != 1.0 || steps != 0 {
            let to = self.zoom.unwrap_or(fit) * wheel * 1.25f32.powi(steps);
            self.zoom = Some(to.clamp(0.02, 16.0));
        }
        let size = full * self.zoom.unwrap_or(fit);
        egui::ScrollArea::both()
            .id_salt("picture")
            .auto_shrink(false)
            .scroll_source(egui::scroll_area::ScrollSource::ALL)
            .show(ui, |ui| {
                let (rect, _) = ui.allocate_exact_size(size.max(room), egui::Sense::hover());
                let place = egui::Align2::CENTER_CENTER.align_size_within_rect(size, rect);
                egui::Image::new((texture.id(), size)).paint_at(ui, place);
            });
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        ui.selectable_value(&mut self.zoom, None, tr("Paskan", "Fit"));
        ui.selectable_value(&mut self.zoom, Some(1.0), "100%");
        if let Some(zoom) = self.zoom.filter(|z| *z != 1.0) {
            ui.label(format!("{:.0}%", zoom * 100.0));
        }
        ui.weak(format!("{} × {}", self.size[0], self.size[1]));
    }
}

pub struct Viewer {
    pub name: String,
    data: Vec<u8>,
    lines: Vec<String>,
    mode: Mode,
    picture: Option<Picture>,
    problem: String,
    /// The row of the list this came from, and the password it needed.
    pub key: String,
    pub password: Option<String>,
    find: String,
    hit: Option<usize>,
    jump: bool,
    encoding: &'static encoding_rs::Encoding,
}

const ENCODINGS: [&encoding_rs::Encoding; 5] = [
    encoding_rs::UTF_8,
    encoding_rs::UTF_16LE,
    encoding_rs::WINDOWS_1252,
    encoding_rs::SHIFT_JIS,
    encoding_rs::GBK,
];

impl Viewer {
    /// `side` is the longest side the graphics card takes.
    pub fn new(name: String, data: Vec<u8>, side: usize) -> Viewer {
        let (picture, problem) = match Picture::read(&data, side.min(8192) as u32) {
            Some(Ok(picture)) => (Some(picture), String::new()),
            Some(Err(problem)) => (None, problem),
            None => (None, String::new()),
        };
        let head = &data[..data.len().min(4096)];
        let marked = encoding_rs::Encoding::for_bom(head).map(|b| b.0);
        // A cut in the middle of a character at the end of `head` is fine.
        let utf8 = match std::str::from_utf8(head) {
            Ok(_) => true,
            Err(e) => e.valid_up_to() + 4 > head.len(),
        };
        let encoding = marked.unwrap_or(if utf8 {
            encoding_rs::UTF_8
        } else {
            encoding_rs::WINDOWS_1252
        });
        let binary = marked.is_none() && head.contains(&0);
        let mut out = Viewer {
            name,
            data,
            lines: Vec::new(),
            mode: if picture.is_some() {
                Mode::Picture
            } else if binary {
                Mode::Hex
            } else {
                Mode::Text
            },
            picture,
            problem,
            key: String::new(),
            password: None,
            find: String::new(),
            hit: None,
            jump: false,
            encoding,
        };
        if out.picture.is_none() {
            out.decode();
        }
        out
    }

    fn decode(&mut self) {
        let (text, ..) = self.encoding.decode(&self.data);
        self.lines = text
            .lines()
            .map(|l| {
                // One endless line would be laid out again in every frame.
                let l = l.replace('\t', "    ");
                match l.char_indices().nth(5000) {
                    Some((at, _)) => format!("{}…", &l[..at]),
                    None => l,
                }
            })
            .collect();
    }

    fn hex_line(&self, at: usize) -> String {
        let bytes = &self.data[at * 16..self.data.len().min(at * 16 + 16)];
        let mut out = format!("{:08X}  ", at * 16);
        for i in 0..16 {
            match bytes.get(i) {
                Some(b) => out += &format!("{b:02X} "),
                None => out += "   ",
            }
            if i == 7 {
                out.push(' ');
            }
        }
        out.push(' ');
        out.extend(bytes.iter().map(|b| {
            if (0x20..0x7f).contains(b) {
                *b as char
            } else {
                '.'
            }
        }));
        out
    }

    fn count(&self) -> usize {
        if self.mode == Mode::Hex {
            self.data.len().div_ceil(16)
        } else {
            self.lines.len()
        }
    }

    fn search(&mut self) {
        if self.find.is_empty() {
            return;
        }
        let wanted = self.find.to_lowercase();
        let count = self.count();
        let start = self.hit.map_or(0, |h| h + 1);
        self.hit = (start..count).chain(0..start.min(count)).find(|i| {
            if self.mode == Mode::Hex {
                self.hex_line(*i).to_lowercase().contains(&wanted)
            } else {
                self.lines[*i].to_lowercase().contains(&wanted)
            }
        });
        self.jump = self.hit.is_some();
    }

    pub fn is_picture(&self) -> bool {
        self.picture.is_some()
    }

    /// `near` says whether there is a picture before and after this one.
    pub fn show(&mut self, egui: &egui::Context, near: [bool; 2]) -> Shown {
        let mut open = true;
        let mut step = 0;
        let screen = egui.content_rect().size();
        egui::Window::new(format!("{} - {}", self.name, tr("Lihat", "View")))
            .id(egui::Id::unique("viewer"))
            .open(&mut open)
            .collapsible(false)
            .default_size(screen * 0.8)
            .max_size(screen * 0.95)
            .show(egui, |ui| {
                ui.horizontal(|ui| {
                    let mode = self.mode;
                    if self.picture.is_some() {
                        let label = tr("Gambar", "Picture");
                        ui.selectable_value(&mut self.mode, Mode::Picture, label);
                    }
                    ui.selectable_value(&mut self.mode, Mode::Text, tr("Teks", "Text"));
                    let label = tr("Heksadesimal", "Hexadecimal");
                    ui.selectable_value(&mut self.mode, Mode::Hex, label);
                    if self.mode != mode {
                        self.hit = None;
                        if self.mode == Mode::Text && self.lines.is_empty() {
                            self.decode();
                        }
                    }
                    if self.mode == Mode::Picture {
                        ui.separator();
                        for (at, arrow, tip) in [
                            (0, "⏴", tr("Gambar sebelumnya", "Previous picture")),
                            (1, "⏵", tr("Gambar berikutnya", "Next picture")),
                        ] {
                            let button = ui.add_enabled(near[at], egui::Button::new(arrow));
                            if button.on_hover_text(tip).clicked() {
                                step = [-1, 1][at];
                            }
                        }
                        ui.separator();
                        if let Some(picture) = &mut self.picture {
                            picture.controls(ui);
                        }
                        return;
                    }
                    let before = self.encoding;
                    egui::ComboBox::from_id_salt("encoding")
                        .selected_text(self.encoding.name())
                        .show_ui(ui, |ui| {
                            for e in ENCODINGS {
                                ui.selectable_value(&mut self.encoding, e, e.name());
                            }
                        });
                    if before != self.encoding {
                        self.decode();
                    }
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut self.find)
                            .hint_text(tr("Cari", "Find"))
                            .desired_width(180.0),
                    );
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui.button(tr("Berikutnya", "Next")).clicked() || enter {
                        self.search();
                        if enter {
                            edit.request_focus();
                        }
                    }
                    if ui.button(tr("Salin semua", "Copy all")).clicked() {
                        ui.ctx().copy_text(self.lines.join("\n"));
                    }
                });
                if !self.problem.is_empty() {
                    ui.colored_label(ui.visuals().error_fg_color, &self.problem);
                }
                ui.separator();
                if self.mode == Mode::Picture {
                    if let Some(picture) = &mut self.picture {
                        picture.show(ui);
                    }
                    return;
                }
                let height = ui.text_style_height(&egui::TextStyle::Monospace);
                let count = self.count();
                let mut area = egui::ScrollArea::both()
                    .id_salt(self.mode == Mode::Hex)
                    .auto_shrink(false);
                if std::mem::take(&mut self.jump) {
                    let step = height + ui.spacing().item_spacing.y;
                    let at = self.hit.unwrap_or(0).saturating_sub(5);
                    area = area.vertical_scroll_offset(at as f32 * step);
                }
                area.show_rows(ui, height, count, |ui, range| {
                    for i in range {
                        let line = if self.mode == Mode::Hex {
                            self.hex_line(i)
                        } else {
                            self.lines[i].clone()
                        };
                        let mut text = RichText::new(line).monospace();
                        if self.hit == Some(i) {
                            text = text.background_color(ui.visuals().selection.bg_fill);
                        }
                        ui.add(egui::Label::new(text).extend().selectable(true));
                    }
                });
            });
        if self.mode == Mode::Picture {
            egui.input(|i| {
                let any = |keys: [Key; 2]| keys.into_iter().any(|k| i.key_pressed(k));
                if near[0] && any([Key::ArrowLeft, Key::PageUp]) {
                    step = -1;
                } else if near[1] && (any([Key::ArrowRight, Key::PageDown])) {
                    step = 1;
                }
            });
        }
        if !open || egui.input(|i| i.key_pressed(Key::Escape)) {
            Shown::Closed
        } else if step != 0 {
            Shown::Step(step)
        } else {
            Shown::Open
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(width, height, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn pictures_are_known_by_their_contents() {
        let viewer = Viewer::new("photo.dat".into(), png(30, 20), 2048);
        assert_eq!(viewer.picture.as_ref().unwrap().size, [30, 20]);
        assert!(viewer.mode == Mode::Picture && viewer.problem.is_empty());

        let viewer = Viewer::new("not.png".into(), b"just text".to_vec(), 2048);
        assert!(viewer.mode == Mode::Text && viewer.problem.is_empty());
        assert_eq!(viewer.lines, ["just text"]);
    }

    #[test]
    fn damaged_pictures_are_shown_as_data() {
        let mut data = png(30, 20);
        data.truncate(40);
        let viewer = Viewer::new("cut.png".into(), data, 2048);
        assert!(viewer.mode == Mode::Hex && !viewer.problem.is_empty());
    }

    #[test]
    fn large_pictures_are_made_smaller() {
        let viewer = Viewer::new("wide.png".into(), png(400, 100), 200);
        let picture = viewer.picture.unwrap();
        assert_eq!(picture.size, [400, 100]);
        assert_eq!(picture.pixels.unwrap().resolution(), [200, 50]);
    }

    #[test]
    fn picture_names() {
        assert!(is_picture("a/001.JPG") && is_picture("x.webp"));
        assert!(!is_picture("jpg") && !is_picture("a.svg") && !is_picture("a.txt"));
    }
}
