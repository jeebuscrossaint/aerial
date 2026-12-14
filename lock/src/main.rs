//! aerial-lock — a macOS-style screen locker that plays an aerial video
//! behind the clock and password field.
//!
//!   aerial-lock [video]
//!
//! Locks through ext-session-lock-v1: the compositor keeps the screen locked
//! until this program unlocks it after a PAM check, and keeps it locked if
//! this program dies. Nothing here can unlock on an error path.

mod auth;
mod mpv;
mod ui;

use khronos_egl as egl;
use smithay_client_toolkit::{
	compositor::{CompositorHandler, CompositorState},
	output::{OutputHandler, OutputState},
	reexports::{
		calloop::{
			channel,
			ping::make_ping,
			timer::{TimeoutAction, Timer},
			EventLoop, LoopHandle,
		},
		calloop_wayland_source::WaylandSource,
	},
	registry::{ProvidesRegistryState, RegistryState},
	registry_handlers,
	seat::{
		keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
		Capability, SeatHandler, SeatState,
	},
	session_lock::{
		SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface,
		SessionLockSurfaceConfigure,
	},
};
use std::ffi::c_void;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wayland_client::{
	globals::registry_queue_init,
	protocol::{wl_keyboard, wl_output, wl_seat, wl_surface},
	Connection, Proxy, QueueHandle,
};
use wayland_egl::WlEglSurface;

type Egl = egl::DynamicInstance<egl::EGL1_4>;

struct Surf {
	output: wl_output::WlOutput,
	lock: SessionLockSurface,
	window: Option<WlEglSurface>,
	surface: Option<egl::Surface>,
	w: u32,
	h: u32,
	scale: i32,
}

struct App {
	conn: Connection,
	loop_handle: LoopHandle<'static, App>,
	registry_state: RegistryState,
	compositor_state: CompositorState,
	output_state: OutputState,
	seat_state: SeatState,
	lock: Option<SessionLock>,
	surfaces: Vec<Surf>,
	keyboard: Option<wl_keyboard::WlKeyboard>,

	egl: Arc<Egl>,
	display: egl::Display,
	config: egl::Config,
	context: egl::Context,
	gl: glow::Context,
	ui: ui::Ui,
	player: Option<mpv::Player>,

	password: String,
	state: ui::State,
	auth_tx: channel::Sender<Result<(), String>>,
	exit: bool,
}

fn main() {
	if let Err(e) = run() {
		eprintln!("aerial-lock: {e}");
		std::process::exit(1);
	}
}

fn run() -> Result<(), String> {
	let video = std::env::args().nth(1);
	// A typo must not lock the screen: anything that is not an existing file
	// is refused before the lock is taken.
	if let Some(v) = &video {
		if v.starts_with('-') || !std::path::Path::new(v).is_file() {
			return Err(format!("not a video file: {v}\nusage: aerial-lock [video]"));
		}
	}
	let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
	let (globals, event_queue) = registry_queue_init::<App>(&conn).map_err(|e| e.to_string())?;
	let qh = event_queue.handle();
	let mut event_loop: EventLoop<App> = EventLoop::try_new().map_err(|e| e.to_string())?;

	// GL comes up before locking, on a surfaceless context, so a GL failure
	// exits with the screen untouched rather than locked and blank.
	let egl = Arc::new(unsafe { Egl::load_required() }.map_err(|e| e.to_string())?);
	let display = unsafe { egl.get_display(conn.backend().display_ptr() as *mut c_void) }
		.ok_or("no EGL display")?;
	egl.initialize(display).map_err(|e| e.to_string())?;
	egl.bind_api(egl::OPENGL_ES_API).map_err(|e| e.to_string())?;
	let attrs = [
		// The stencil buffer is what femtovg fills glyph outlines with above
		// 92 px; without it the big clock draws as solid boxes.
		egl::RED_SIZE, 8, egl::GREEN_SIZE, 8, egl::BLUE_SIZE, 8, egl::ALPHA_SIZE, 8, egl::STENCIL_SIZE, 8,
		egl::SURFACE_TYPE, egl::WINDOW_BIT, egl::RENDERABLE_TYPE, egl::OPENGL_ES3_BIT,
		egl::NONE,
	];
	let config = egl.choose_first_config(display, &attrs).map_err(|e| e.to_string())?.ok_or("no EGL config")?;
	let context = egl
		.create_context(display, config, None, &[egl::CONTEXT_MAJOR_VERSION, 3, egl::NONE])
		.map_err(|e| e.to_string())?;
	egl.make_current(display, None, None, Some(context)).map_err(|e| e.to_string())?;

	let load = {
		let egl = egl.clone();
		move |name: &std::ffi::CStr| -> *const c_void {
			egl.get_proc_address(name.to_str().unwrap_or("")).map_or(std::ptr::null(), |f| f as *const c_void)
		}
	};
	let gl = unsafe { glow::Context::from_loader_function_cstr(load.clone()) };
	let renderer = unsafe { femtovg::renderer::OpenGl::new_from_function_cstr(load.clone()) }
		.map_err(|e| format!("{e:?}"))?;
	let ui = ui::Ui::new(renderer)?;

	let (ping, ping_source) = make_ping().map_err(|e| e.to_string())?;
	let player = video.as_deref().and_then(|v| {
		let loader: mpv::ProcLoader = Box::new(move |n| load(n) as *mut c_void);
		mpv::Player::new(v, loader, Box::new(move || ping.ping()))
			.map_err(|e| eprintln!("aerial-lock: no video: {e}"))
			.ok()
	});

	let (auth_tx, auth_rx) = channel::channel();
	let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
	let mut app = App {
		conn: conn.clone(),
		loop_handle: event_loop.handle(),
		registry_state: RegistryState::new(&globals),
		compositor_state: CompositorState::bind(&globals, &qh).map_err(|e| e.to_string())?,
		output_state: OutputState::new(&globals, &qh),
		seat_state: SeatState::new(&globals, &qh),
		lock: None,
		surfaces: Vec::new(),
		keyboard: None,
		egl,
		display,
		config,
		context,
		gl,
		ui,
		player,
		password: String::new(),
		state: ui::State { user, typed: 0, checking: false, failed_at: None, caps: false },
		auth_tx,
		exit: false,
	};

	let lock_state = SessionLockState::new(&globals, &qh);
	app.lock = Some(lock_state.lock(&qh).map_err(|_| "compositor has no ext-session-lock")?);
	let outputs: Vec<_> = app.output_state.outputs().collect();
	for output in outputs {
		app.add_surface(&output, &qh);
	}

	let handle = event_loop.handle();
	WaylandSource::new(conn, event_queue).insert(handle.clone()).map_err(|e| e.to_string())?;
	handle.insert_source(ping_source, |_, _, app| app.redraw()).map_err(|e| e.to_string())?;
	handle
		.insert_source(auth_rx, |event, _, app| {
			if let channel::Event::Msg(result) = event {
				app.auth_done(result);
			}
		})
		.map_err(|e| e.to_string())?;
	// The clock.
	handle
		.insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, app| {
			app.redraw();
			TimeoutAction::ToDuration(Duration::from_secs(1))
		})
		.map_err(|e| e.to_string())?;

	while !app.exit {
		event_loop.dispatch(Duration::from_millis(100), &mut app).map_err(|e| e.to_string())?;
	}
	Ok(())
}

impl App {
	fn add_surface(&mut self, output: &wl_output::WlOutput, qh: &QueueHandle<Self>) {
		let Some(lock) = self.lock.as_ref() else { return };
		let surface = self.compositor_state.create_surface(qh);
		let lock = lock.create_lock_surface(surface, output, qh);
		let scale = self.output_state.info(output).map_or(1, |i| i.scale_factor);
		self.surfaces.push(Surf { output: output.clone(), lock, window: None, surface: None, w: 0, h: 0, scale });
	}

	fn redraw(&mut self) {
		if let Some(p) = &self.player {
			p.update();
		}
		for s in &self.surfaces {
			let Some(surface) = s.surface else { continue };
			if self.egl.make_current(self.display, Some(surface), Some(surface), Some(self.context)).is_err() {
				continue;
			}
			unsafe {
				use glow::HasContext;
				self.gl.viewport(0, 0, s.w as i32, s.h as i32);
				self.gl.clear_color(0.0, 0.0, 0.0, 1.0);
				self.gl.clear(glow::COLOR_BUFFER_BIT);
			}
			if let Some(p) = &self.player {
				p.render(s.w as i32, s.h as i32);
			}
			self.ui.draw(s.w, s.h, s.scale as f32, &self.state);
			let _ = self.egl.swap_buffers(self.display, surface);
		}
	}

	fn key(&mut self, event: KeyEvent) {
		if self.state.checking {
			return;
		}
		match event.keysym {
			Keysym::Return | Keysym::KP_Enter => self.submit(),
			Keysym::BackSpace => {
				self.password.pop();
			}
			Keysym::Escape => self.password.clear(),
			_ => {
				if let Some(text) = event.utf8 {
					self.password.extend(text.chars().filter(|c| !c.is_control()));
				}
			}
		}
		self.state.typed = self.password.chars().count();
		self.redraw();
	}

	fn submit(&mut self) {
		if self.password.is_empty() {
			return;
		}
		self.state.checking = true;
		let password = std::mem::take(&mut self.password);
		let user = self.state.user.clone();
		let tx = self.auth_tx.clone();
		std::thread::spawn(move || {
			let _ = tx.send(auth::check(&user, &password));
		});
	}

	fn auth_done(&mut self, result: Result<(), String>) {
		self.state.checking = false;
		self.state.typed = 0;
		match result {
			// The only path that unlocks.
			Ok(()) => {
				if let Some(lock) = self.lock.take() {
					lock.unlock();
					let _ = self.conn.roundtrip();
				}
				self.exit = true;
			}
			Err(e) => {
				eprintln!("aerial-lock: authentication failed: {e}");
				self.state.failed_at = Some(Instant::now());
				// Animate the shake even without video driving redraws.
				let _ = self.loop_handle.insert_source(
					Timer::from_duration(Duration::from_millis(16)),
					|_, _, app| {
						app.redraw();
						match app.state.failed_at {
							Some(t) if t.elapsed() < Duration::from_millis(1600) => {
								TimeoutAction::ToDuration(Duration::from_millis(16))
							}
							_ => TimeoutAction::Drop,
						}
					},
				);
			}
		}
		self.redraw();
	}
}

impl SessionLockHandler for App {
	fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {}

	fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
		// The compositor refused the lock (another locker holds it). Nothing
		// was locked by us, so exiting leaves the session as it was.
		eprintln!("aerial-lock: the compositor did not grant the lock");
		self.exit = true;
	}

	fn configure(
		&mut self,
		_: &Connection,
		_: &QueueHandle<Self>,
		surface: SessionLockSurface,
		configure: SessionLockSurfaceConfigure,
		_: u32,
	) {
		let Some(s) = self.surfaces.iter_mut().find(|s| s.lock.wl_surface() == surface.wl_surface()) else { return };
		let (w, h) = configure.new_size;
		s.w = w * s.scale as u32;
		s.h = h * s.scale as u32;
		s.lock.wl_surface().set_buffer_scale(s.scale);
		match &s.window {
			Some(win) => win.resize(s.w as i32, s.h as i32, 0, 0),
			None => {
				let Ok(win) = WlEglSurface::new(s.lock.wl_surface().id(), s.w as i32, s.h as i32) else { return };
				let egl_surface = unsafe {
					self.egl.create_window_surface(self.display, self.config, win.ptr() as egl::NativeWindowType, None)
				};
				let Ok(egl_surface) = egl_surface else { return };
				s.surface = Some(egl_surface);
				s.window = Some(win);
				let _ = self.egl.make_current(self.display, Some(egl_surface), Some(egl_surface), Some(self.context));
				let _ = self.egl.swap_interval(self.display, 0);
			}
		}
		self.redraw();
	}
}

impl SeatHandler for App {
	fn seat_state(&mut self) -> &mut SeatState {
		&mut self.seat_state
	}
	fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
	fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
		if cap == Capability::Keyboard && self.keyboard.is_none() {
			self.keyboard = self
				.seat_state
				.get_keyboard_with_repeat(
					qh,
					&seat,
					None,
					self.loop_handle.clone(),
					Box::new(|app, _, event| app.key(event)),
				)
				.ok();
		}
	}
	fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
		if cap == Capability::Keyboard {
			if let Some(k) = self.keyboard.take() {
				k.release();
			}
		}
	}
	fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for App {
	fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
	fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {}
	fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
		self.key(event);
	}
	fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
	fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
	fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, m: Modifiers, _: RawModifiers, _: u32) {
		if self.state.caps != m.caps_lock {
			self.state.caps = m.caps_lock;
			self.redraw();
		}
	}
}

impl CompositorHandler for App {
	fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
	fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
	fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
	fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
	fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
	fn output_state(&mut self) -> &mut OutputState {
		&mut self.output_state
	}
	// A monitor plugged in while locked gets its own lock surface.
	fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
		if self.surfaces.iter().all(|s| s.output != output) {
			self.add_surface(&output, qh);
		}
	}
	fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
	fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
		self.surfaces.retain(|s| s.output != output);
	}
}

impl ProvidesRegistryState for App {
	fn registry(&mut self) -> &mut RegistryState {
		&mut self.registry_state
	}
	registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_registry!(App);
smithay_client_toolkit::delegate_dispatch2!(App);
