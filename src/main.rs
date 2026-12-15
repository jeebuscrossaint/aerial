//! aerial — Apple TV aerial videos as an idle screensaver on Hyprland.
//!
//!   aerial start          play aerials fullscreen; any key, click or mouse move stops it
//!   aerial stop           stop playing (hypridle on-resume)
//!   aerial lock           lock the screen with an aerial inside the lock (hypridle lock_cmd)
//!   aerial fetch [N|all]  download clips for instant, offline play (default all)
//!
//! Day clips play from 07:00 to 19:00, night clips otherwise, and none repeats
//! until every clip of that kind has played. Downloaded clips play from disk;
//! with none downloaded for the time of day, it streams from Apple instead.
//!
//! Apple serves these from a chain that ends at Apple Root CA, which is not in
//! the system trust store, so every download is verified against that root
//! (apple-root-ca.pem, SHA-256 B0:B1:73:0E:...:F0:24) rather than unverified.

use chrono::Timelike;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{exit, Command, Stdio};
use std::{env, fs};

const URL: &str = "https://sylvan.apple.com/Aerials/2x/Videos";
/// mpv's exit code when the viewer, not the end of a clip, stopped it.
const QUIT: i32 = 4;
/// The window class mpv runs under; also how `stop` finds it.
const APP_ID: &str = "--wayland-app-id=aerial";

const VIDEOS: &str = include_str!("../videos.txt");
const CA: &str = include_str!("../apple-root-ca.pem");
const INPUT_CONF: &str = include_str!("../input.conf");
const SCRIPT: &str = include_str!("../aerial.lua");

const USAGE: &str = "\
aerial start          play aerials fullscreen; any key, click or mouse move stops it
aerial stop           stop playing (hypridle on-resume)
aerial lock           lock the screen with an aerial inside the lock (hypridle lock_cmd)
aerial fetch [N|all]  download clips for instant, offline play (default all)
";

struct Dirs {
	cache: PathBuf,
	state: PathBuf,
	/// Where mpv and curl find the embedded files: they take paths, not text.
	share: PathBuf,
	/// Holds the player loop's pid while it runs.
	pid: PathBuf,
}

fn main() {
	let args: Vec<String> = env::args().skip(1).collect();
	let d = match dirs() {
		Ok(d) => d,
		Err(e) => fail(e),
	};
	let result = match args.first().map(String::as_str) {
		Some("start") => start(&d),
		Some("stop") => stop(&d),
		Some("lock") => lock(&d),
		Some("fetch") => fetch(&d, args.get(1).map(String::as_str)),
		Some("__loop") => run_loop(&d),
		Some("__next") => source(&d).map(|src| println!("{src}")),
		_ => {
			eprint!("{USAGE}");
			exit(2)
		}
	};
	if let Err(e) = result {
		fail(e)
	}
}

fn fail(e: io::Error) -> ! {
	eprintln!("aerial: {e}");
	exit(1)
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
	match env::var_os(var) {
		Some(v) if !v.is_empty() => PathBuf::from(v),
		_ => PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(fallback),
	}
}

fn dirs() -> io::Result<Dirs> {
	let runtime = env::var_os("XDG_RUNTIME_DIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
	let d = Dirs {
		cache: xdg("XDG_CACHE_HOME", ".cache").join("aerial"),
		state: xdg("XDG_STATE_HOME", ".local/state").join("aerial"),
		share: runtime.join("aerial"),
		pid: runtime.join("aerial.pid"),
	};
	fs::create_dir_all(&d.cache)?;
	fs::create_dir_all(&d.state)?;
	Ok(d)
}

/// Writes an embedded file where mpv or curl can read it, unless it is there already.
fn share(d: &Dirs, name: &str, text: &str) -> io::Result<PathBuf> {
	fs::create_dir_all(&d.share)?;
	let path = d.share.join(name);
	if fs::read_to_string(&path).ok().as_deref() != Some(text) {
		let part = d.share.join(format!("{name}.part"));
		fs::write(&part, text)?;
		fs::rename(&part, &path)?;
	}
	Ok(path)
}

fn kind() -> &'static str {
	let h = chrono::Local::now().hour();
	if (7..19).contains(&h) { "day" } else { "night" }
}

fn all_of(kind: &str) -> Vec<&'static str> {
	VIDEOS
		.lines()
		.filter_map(|l| {
			let mut f = l.split_whitespace();
			(f.next() == Some(kind)).then(|| f.next()).flatten()
		})
		.collect()
}

/// Downloaded clips of a kind, or nothing.
fn cached_of(d: &Dirs, kind: &str) -> Vec<&'static str> {
	all_of(kind).into_iter().filter(|c| d.cache.join(c).is_file()).collect()
}

fn random(n: usize) -> usize {
	(RandomState::new().build_hasher().finish() % n as u64) as usize
}

/// A clip from the pool, never repeating one until all of that kind have played.
fn next(d: &Dirs, kind: &str, pool: &[&'static str]) -> io::Result<&'static str> {
	let played_path = d.state.join(format!("played-{kind}"));
	let played = fs::read_to_string(&played_path).unwrap_or_default();
	let mut left: Vec<_> = pool.iter().copied().filter(|c| !played.lines().any(|p| p == *c)).collect();
	if left.is_empty() {
		fs::write(&played_path, "")?;
		left = pool.to_vec();
	}
	let clip = left[random(left.len())];
	let mut f = fs::OpenOptions::new().create(true).append(true).open(&played_path)?;
	writeln!(f, "{clip}")?;
	Ok(clip)
}

/// The next clip to play: a cached path, or Apple's URL when none is cached.
fn source(d: &Dirs) -> io::Result<String> {
	let k = kind();
	let pool = cached_of(d, k);
	Ok(if pool.is_empty() {
		format!("{URL}/{}", next(d, k, &all_of(k))?)
	} else {
		d.cache.join(next(d, k, &pool)?).to_string_lossy().into_owned()
	})
}

/// Plays clips until the viewer stops it; returns mpv's exit code. aerial.lua
/// queues each next clip through `__next`, so one window lasts the session.
fn play(d: &Dirs) -> io::Result<Option<i32>> {
	let src = source(d)?;
	let input = share(d, "input.conf", INPUT_CONF)?;
	let script = share(d, "aerial.lua", SCRIPT)?;
	let ca = share(d, "apple-root-ca.pem", CA)?;
	// --no-config: the user's mpv setup (uosc, osd) has no place here. Any key,
	// click or mouse movement quits with QUIT, which ends the loop.
	// --gpu-api=opengl: Vulkan enumerates every GPU, waking the suspended
	// NVIDIA dGPU for ~3 s before the window appears; EGL stays on the Intel GPU.
	let status = Command::new("mpv")
		.args(["--no-config", "--really-quiet", "--no-audio", "--fullscreen", APP_ID])
		.args(["--gpu-api=opengl", "--hwdec=vaapi", "--panscan=1.0", "--cursor-autohide=always", "--osd-level=0"])
		.args(["--stop-screensaver=no", "--no-input-default-bindings", "--input-terminal=no"])
		.arg(format!("--input-conf={}", input.display()))
		.arg(format!("--script={}", script.display()))
		.arg(format!("--script-opts-append=aerial-exe={}", env::current_exe()?.display()))
		.arg("--tls-verify=yes")
		.arg(format!("--tls-ca-file={}", ca.display()))
		.arg(src)
		.status()?;
	Ok(status.code())
}

fn read_pid(path: &Path) -> Option<i32> {
	fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn alive(pid: i32) -> bool {
	Path::new(&format!("/proc/{pid}")).exists()
}

/// Pids of processes matching a test on their /proc entry.
fn pids(test: impl Fn(&Path) -> bool) -> Vec<i32> {
	let Ok(entries) = fs::read_dir("/proc") else { return Vec::new() };
	entries
		.flatten()
		.filter_map(|e| {
			let pid: i32 = e.file_name().to_str()?.parse().ok()?;
			test(&e.path()).then_some(pid)
		})
		.collect()
}

fn running(name: &str) -> bool {
	!pids(|p| fs::read_to_string(p.join("comm")).is_ok_and(|c| c.trim_end() == name)).is_empty()
}

fn start(d: &Dirs) -> io::Result<()> {
	if read_pid(&d.pid).is_some_and(alive) {
		return Ok(());
	}
	// The loop runs in its own process so hypridle's command returns at once.
	// No stdin: mpv reads keys from an inherited terminal and quits on them.
	Command::new(env::current_exe()?).arg("__loop").stdin(Stdio::null()).spawn()?;
	Ok(())
}

fn run_loop(d: &Dirs) -> io::Result<()> {
	let me = std::process::id() as i32;
	fs::write(&d.pid, format!("{me}\n"))?;
	// The loop runs while the pid file exists, so `stop` ends it by removing the
	// file even if it lands between two clips.
	let result = (|| -> io::Result<()> {
		while d.pid.exists() {
			if play(d)? == Some(QUIT) {
				break;
			}
		}
		Ok(())
	})();
	if read_pid(&d.pid) == Some(me) {
		let _ = fs::remove_file(&d.pid);
	}
	result
}

fn stop(d: &Dirs) -> io::Result<()> {
	if !d.pid.exists() {
		return Ok(());
	}
	// While locked by hyprlock it is the lock screen's backdrop: typing the
	// password is input, but must not stop it (and uncover the windows behind
	// the lock).
	if running("hyprlock") {
		return Ok(());
	}
	// Opening the fullscreen player moves focus, which Hyprland follows with a
	// cursor warp that hypridle reads as the user coming back: it fires
	// on-resume within a second of on-timeout. A real return that soon is
	// indistinguishable and harmless to ignore; the next one stops it.
	let grace = env::var("AERIAL_GRACE").ok().and_then(|g| g.parse().ok()).unwrap_or(2);
	let age = fs::metadata(&d.pid)?
		.modified()?
		.elapsed()
		.unwrap_or_default()
		.as_secs();
	if age < grace {
		return Ok(());
	}
	let _ = fs::remove_file(&d.pid);
	let players = pids(|p| {
		fs::read(p.join("cmdline")).is_ok_and(|c| c.split(|b| *b == 0).any(|a| a == APP_ID.as_bytes()))
	});
	for pid in players {
		unsafe { libc::kill(pid, libc::SIGTERM) };
	}
	Ok(())
}

fn lock(d: &Dirs) -> io::Result<()> {
	// aerial-lock plays the clip itself, inside the lock: nothing of the
	// desktop is ever drawn behind it. hyprlock is the fallback.
	let k = kind();
	let mut pool = cached_of(d, k);
	if pool.is_empty() {
		pool = cached_of(d, "day");
		pool.extend(cached_of(d, "night"));
	}
	let sibling = env::current_exe()?.with_file_name("aerial-lock");
	let mut locker = Command::new(if sibling.is_file() { sibling } else { PathBuf::from("aerial-lock") });
	if !pool.is_empty() {
		locker.arg(d.cache.join(next(d, k, &pool)?));
	}
	let e = locker.exec();
	eprintln!("aerial: aerial-lock: {e}; falling back to hyprlock");
	Err(Command::new("hyprlock").exec())
}

/// Downloads a clip into the cache. `-C -` resumes a .part left by an
/// interrupted run instead of starting over.
fn save(d: &Dirs, ca: &Path, clip: &str) -> io::Result<()> {
	let path = d.cache.join(clip);
	if path.is_file() {
		return Ok(());
	}
	let part = d.cache.join(format!("{clip}.part"));
	let ok = Command::new("curl")
		.args(["-fL", "--cacert"])
		.arg(ca)
		.args(["-C", "-", "-o"])
		.arg(&part)
		.arg(format!("{URL}/{clip}"))
		.status()?
		.success();
	if !ok {
		return Err(io::Error::other("curl failed"));
	}
	fs::rename(part, path)
}

fn fetch(d: &Dirs, n: Option<&str>) -> io::Result<()> {
	let clips: Vec<&str> = VIDEOS.lines().filter_map(|l| l.split_whitespace().nth(1)).collect();
	let total = clips.len();
	let n = match n {
		None | Some("all") => total,
		Some(s) => s
			.parse()
			.map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, format!("not a number: {s}")))?,
	};
	let ca = share(d, "apple-root-ca.pem", CA)?;
	let mut i = 0;
	for c in clips.iter().filter(|c| !d.cache.join(c).is_file()) {
		if i >= n {
			break;
		}
		i += 1;
		println!("aerial: [{i}/{n}] {c}");
		if let Err(e) = save(d, &ca, c) {
			eprintln!("aerial: failed: {c}: {e}");
		}
	}
	let have = clips.iter().filter(|c| d.cache.join(c).is_file()).count();
	println!("aerial: {have}/{total} clips in {}", d.cache.display());
	Ok(())
}
