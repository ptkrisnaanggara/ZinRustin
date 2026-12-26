//! The internal viewer: text or hexadecimal.

use crate::i18n::tr;
use eframe::egui::{self, RichText};

pub struct Viewer {
    pub name: String,
    data: Vec<u8>,
    lines: Vec<String>,
    hex: bool,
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
    pub fn new(name: String, data: Vec<u8>) -> Viewer {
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
            hex: binary,
            find: String::new(),
            hit: None,
            jump: false,
            encoding,
        };
        out.decode();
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

    fn search(&mut self) {
        if self.find.is_empty() {
            return;
        }
        let wanted = self.find.to_lowercase();
        let count = if self.hex {
            self.data.len().div_ceil(16)
        } else {
            self.lines.len()
        };
        let start = self.hit.map_or(0, |h| h + 1);
        self.hit = (start..count).chain(0..start.min(count)).find(|i| {
            if self.hex {
                self.hex_line(*i).to_lowercase().contains(&wanted)
            } else {
                self.lines[*i].to_lowercase().contains(&wanted)
            }
        });
        self.jump = self.hit.is_some();
    }

    /// Returns whether the viewer stays open.
    pub fn show(&mut self, egui: &egui::Context) -> bool {
        let mut open = true;
        let screen = egui.content_rect().size();
        egui::Window::new(format!("{} - {}", self.name, tr("Lihat", "View")))
            .id(egui::Id::unique("viewer"))
            .open(&mut open)
            .collapsible(false)
            .default_size(screen * 0.8)
            .max_size(screen * 0.95)
            .show(egui, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.hex, false, tr("Teks", "Text"));
                    ui.selectable_value(&mut self.hex, true, tr("Heksadesimal", "Hexadecimal"));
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
                ui.separator();
                let height = ui.text_style_height(&egui::TextStyle::Monospace);
                let count = if self.hex {
                    self.data.len().div_ceil(16)
                } else {
                    self.lines.len()
                };
                let mut area = egui::ScrollArea::both()
                    .id_salt(self.hex)
                    .auto_shrink(false);
                if std::mem::take(&mut self.jump) {
                    let step = height + ui.spacing().item_spacing.y;
                    let at = self.hit.unwrap_or(0).saturating_sub(5);
                    area = area.vertical_scroll_offset(at as f32 * step);
                }
                area.show_rows(ui, height, count, |ui, range| {
                    for i in range {
                        let line = if self.hex {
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
        open && !egui.input(|i| i.key_pressed(egui::Key::Escape))
    }
}
