//! The macOS lock layout, drawn with femtovg over the video: date and a big
//! clock at the top, name and a frosted password pill at the bottom.

use chrono::Local;
use femtovg::{renderer::OpenGl, Align, Baseline, Canvas, Color, FontId, Paint, Path};
use std::process::Command;
use std::time::Instant;

pub struct State {
	pub user: String,
	pub typed: usize,
	pub checking: bool,
	pub failed_at: Option<Instant>,
	pub caps: bool,
}

struct Fonts {
	heavy: FontId,
	regular: FontId,
	semibold: FontId,
	/// Fallback for icons (battery) that SF Pro does not have.
	symbols: FontId,
}

pub struct Ui {
	canvas: Canvas<OpenGl>,
	fonts: Fonts,
	accent: Color,
	danger: Color,
	warn: Color,
}

const WHITE: Color = Color::rgbaf(1.0, 1.0, 1.0, 0.95);
const SOFT: Color = Color::rgbaf(1.0, 1.0, 1.0, 0.65);
const SHADOW: Color = Color::rgbaf(0.0, 0.0, 0.0, 0.35);

/// A font file for a fontconfig pattern, so SF Pro is found wherever the
/// package put it.
fn font_file(pattern: &str) -> Option<String> {
	let out = Command::new("fc-match").args(["-f", "%{file}", pattern]).output().ok()?;
	let path = String::from_utf8(out.stdout).ok()?;
	(!path.is_empty()).then_some(path)
}

/// coat's hyprlock colours ($base0D = 8eccdd), so the pill follows the scheme.
fn coat_color(key: &str, fallback: Color) -> Color {
	let path = std::env::var("HOME").unwrap_or_default() + "/.config/hypr/hyprlock-colors.conf";
	let Ok(text) = std::fs::read_to_string(path) else { return fallback };
	for line in text.lines() {
		let Some((k, v)) = line.split_once('=') else { continue };
		if k.trim() == format!("${key}") {
			let hex = v.trim();
			if hex.len() == 6 {
				if let Ok(n) = u32::from_str_radix(hex, 16) {
					return Color::rgb((n >> 16) as u8, (n >> 8) as u8, n as u8);
				}
			}
		}
	}
	fallback
}

fn battery() -> Option<String> {
	for entry in std::fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
		let p = entry.path();
		let name = entry.file_name().to_string_lossy().into_owned();
		if !name.starts_with("BAT") {
			continue;
		}
		let cap = std::fs::read_to_string(p.join("capacity")).ok()?;
		let status = std::fs::read_to_string(p.join("status")).unwrap_or_default();
		let icon = if status.trim() == "Charging" { "󰂄" } else { "󰁹" };
		return Some(format!("{icon}  {}%", cap.trim()));
	}
	None
}

impl Ui {
	pub fn new(renderer: OpenGl) -> Result<Self, String> {
		let mut canvas = Canvas::new(renderer).map_err(|e| format!("{e:?}"))?;
		let mut load = |pattern: &str| -> Result<FontId, String> {
			let file = font_file(pattern).ok_or(format!("no font for {pattern}"))?;
			canvas.add_font(&file).map_err(|e| format!("{file}: {e:?}"))
		};
		let fonts = Fonts {
			heavy: load("SF Pro Display:weight=heavy")?,
			regular: load("SF Pro Text")?,
			semibold: load("SF Pro Text:weight=semibold")?,
			symbols: load("Symbols Nerd Font Mono")
				.or_else(|_| load("SFMono Nerd Font Mono"))?,
		};
		Ok(Ui {
			canvas,
			fonts,
			accent: coat_color("base0D", Color::rgb(0x8e, 0xcc, 0xdd)),
			danger: coat_color("base08", Color::rgb(0xd8, 0x85, 0x68)),
			warn: coat_color("base0A", Color::rgb(0xb9, 0x93, 0x53)),
		})
	}

	fn text(&mut self, x: f32, y: f32, s: &str, font: FontId, size: f32, color: Color, align: Align) {
		let mut paint = Paint::color(SHADOW);
		paint.set_font(&[font, self.fonts.symbols]);
		paint.set_font_size(size);
		paint.set_text_align(align);
		paint.set_text_baseline(Baseline::Middle);
		let _ = self.canvas.fill_text(x, y + size * 0.03 + 1.0, s, &paint);
		paint.set_color(color);
		let _ = self.canvas.fill_text(x, y, s, &paint);
	}

	/// `w`/`h` are pixels, `scale` the output scale; layout is in logical units.
	pub fn draw(&mut self, w: u32, h: u32, scale: f32, st: &State) {
		self.canvas.set_size(w, h, 1.0);
		self.canvas.reset_transform();
		self.canvas.scale(scale, scale);
		let (lw, lh) = (w as f32 / scale, h as f32 / scale);
		let cx = lw / 2.0;

		// A light dim so white text reads on bright day clips.
		let mut dim = Path::new();
		dim.rect(0.0, 0.0, lw, lh);
		self.canvas.fill_path(&dim, &Paint::color(Color::rgbaf(0.0, 0.0, 0.0, 0.18)));

		let now = Local::now();
		let (heavy, regular, semibold) = (self.fonts.heavy, self.fonts.regular, self.fonts.semibold);
		self.text(cx, 122.0, &now.format("%A, %B %-d").to_string(), semibold, 24.0, WHITE, Align::Center);
		self.text(cx, 240.0, &now.format("%-H:%M").to_string(), heavy, 150.0, WHITE, Align::Center);
		if let Some(b) = battery() {
			self.text(lw - 40.0, 40.0, &b, regular, 15.0, SOFT, Align::Right);
		}

		// Name, pill and hint, bottom up.
		let shake = st
			.failed_at
			.map(|t| {
				let s = t.elapsed().as_secs_f32();
				if s < 0.45 { (s * 55.0).sin() * 10.0 * (1.0 - s / 0.45) } else { 0.0 }
			})
			.unwrap_or(0.0);
		let (pw, ph) = (300.0, 46.0);
		let px = cx - pw / 2.0 + shake;
		let py = lh - 120.0 - ph;
		self.text(cx, py - 34.0, &st.user, semibold, 17.0, WHITE, Align::Center);

		let mut pill = Path::new();
		pill.rounded_rect(px, py, pw, ph, ph / 2.0);
		// Darker than macOS's light frost: with no blur behind it, a light pill
		// vanishes on bright clips (sun on water, snow).
		self.canvas.fill_path(&pill, &Paint::color(Color::rgbaf(0.0, 0.0, 0.0, 0.32)));
		let rim = if st.failed_at.is_some_and(|t| t.elapsed().as_secs_f32() < 1.5) {
			self.danger
		} else if st.checking {
			self.accent
		} else if st.caps {
			self.warn
		} else {
			Color::rgbaf(1.0, 1.0, 1.0, 0.22)
		};
		let mut stroke = Paint::color(rim);
		stroke.set_line_width(2.0);
		self.canvas.stroke_path(&pill, &stroke);

		if st.typed == 0 {
			self.text(cx + shake, py + ph / 2.0, "Enter Password", regular, 14.0, SOFT, Align::Center);
		} else {
			let n = st.typed.min(24);
			let (r, gap) = (4.5, 14.0);
			let start = cx + shake - gap * (n as f32 - 1.0) / 2.0;
			for i in 0..n {
				let mut dot = Path::new();
				dot.circle(start + gap * i as f32, py + ph / 2.0, r);
				self.canvas.fill_path(&dot, &Paint::color(WHITE));
			}
		}

		let hint = if st.caps { "Caps Lock is on" } else { "Enter Password to unlock" };
		self.text(cx, lh - 80.0, hint, regular, 12.0, SOFT, Align::Center);

		self.canvas.flush();
	}
}
