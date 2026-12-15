//! Just enough of libmpv's render API to draw video into our own GL context.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr;

#[repr(C)]
struct Handle(c_void);
#[repr(C)]
struct RenderContext(c_void);

#[repr(C)]
struct RenderParam {
	kind: c_int,
	data: *mut c_void,
}

#[repr(C)]
struct OpenGlInitParams {
	get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
	ctx: *mut c_void,
}

#[repr(C)]
struct OpenGlFbo {
	fbo: c_int,
	w: c_int,
	h: c_int,
	internal_format: c_int,
}

const PARAM_INVALID: c_int = 0;
const PARAM_API_TYPE: c_int = 1;
const PARAM_OPENGL_INIT_PARAMS: c_int = 2;
const PARAM_OPENGL_FBO: c_int = 3;
const PARAM_FLIP_Y: c_int = 4;

#[link(name = "mpv")]
unsafe extern "C" {
	fn mpv_create() -> *mut Handle;
	fn mpv_initialize(h: *mut Handle) -> c_int;
	fn mpv_set_option_string(h: *mut Handle, name: *const c_char, data: *const c_char) -> c_int;
	fn mpv_command(h: *mut Handle, args: *mut *const c_char) -> c_int;
	fn mpv_terminate_destroy(h: *mut Handle);
	fn mpv_render_context_create(
		res: *mut *mut RenderContext,
		h: *mut Handle,
		params: *mut RenderParam,
	) -> c_int;
	fn mpv_render_context_set_update_callback(
		ctx: *mut RenderContext,
		cb: Option<unsafe extern "C" fn(*mut c_void)>,
		data: *mut c_void,
	);
	fn mpv_render_context_update(ctx: *mut RenderContext) -> u64;
	fn mpv_render_context_render(ctx: *mut RenderContext, params: *mut RenderParam) -> c_int;
	fn mpv_render_context_free(ctx: *mut RenderContext);
}

pub type ProcLoader = Box<dyn Fn(&CStr) -> *mut c_void>;

unsafe extern "C" fn get_proc(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
	let loader = unsafe { &*(ctx as *const ProcLoader) };
	loader(unsafe { CStr::from_ptr(name) })
}

unsafe extern "C" fn on_update(data: *mut c_void) {
	let wake = unsafe { &*(data as *const Box<dyn Fn() + Send + Sync>) };
	wake();
}

pub struct Player {
	handle: *mut Handle,
	render: *mut RenderContext,
	// Boxed so the pointers handed to mpv stay valid for its lifetime.
	_loader: Box<ProcLoader>,
	_wake: Box<Box<dyn Fn() + Send + Sync>>,
}

impl Player {
	/// Needs the GL context current. `wake` runs on mpv's thread whenever a
	/// new frame is ready.
	pub fn new(
		file: &str,
		loader: ProcLoader,
		wake: Box<dyn Fn() + Send + Sync>,
	) -> Result<Self, String> {
		unsafe {
			let handle = mpv_create();
			if handle.is_null() {
				return Err("mpv_create failed".into());
			}
			for (k, v) in [
				("vo", "libmpv"),
				// Intel only. auto-safe settles on NVIDIA's nvdec on a hybrid laptop,
				// which wakes the suspended dGPU: ~2 s before the first frame, plus
				// its power draw. Without the VAAPI driver this decodes in software.
				("hwdec", "vaapi"),
				("aid", "no"),
				("loop-file", "inf"),
				("panscan", "1.0"),
				("terminal", "no"),
				("config", "no"),
				("input-default-bindings", "no"),
			] {
				let (k, v) = (CString::new(k).unwrap(), CString::new(v).unwrap());
				mpv_set_option_string(handle, k.as_ptr(), v.as_ptr());
			}
			if mpv_initialize(handle) < 0 {
				mpv_terminate_destroy(handle);
				return Err("mpv_initialize failed".into());
			}

			let loader = Box::new(loader);
			let mut init = OpenGlInitParams {
				get_proc_address: get_proc,
				ctx: &*loader as *const ProcLoader as *mut c_void,
			};
			let api = CString::new("opengl").unwrap();
			let mut params = [
				RenderParam { kind: PARAM_API_TYPE, data: api.as_ptr() as *mut c_void },
				RenderParam {
					kind: PARAM_OPENGL_INIT_PARAMS,
					data: &mut init as *mut _ as *mut c_void,
				},
				RenderParam { kind: PARAM_INVALID, data: ptr::null_mut() },
			];
			let mut render = ptr::null_mut();
			if mpv_render_context_create(&mut render, handle, params.as_mut_ptr()) < 0 {
				mpv_terminate_destroy(handle);
				return Err("mpv_render_context_create failed".into());
			}
			let wake = Box::new(wake);
			mpv_render_context_set_update_callback(
				render,
				Some(on_update),
				&*wake as *const Box<dyn Fn() + Send + Sync> as *mut c_void,
			);

			let cmd = [CString::new("loadfile").unwrap(), CString::new(file).unwrap()];
			let mut args = [cmd[0].as_ptr(), cmd[1].as_ptr(), ptr::null()];
			mpv_command(handle, args.as_mut_ptr());

			Ok(Player { handle, render, _loader: loader, _wake: wake })
		}
	}

	/// Must be called after every wake before rendering.
	pub fn update(&self) {
		unsafe {
			mpv_render_context_update(self.render);
		}
	}

	/// Draw the current frame into the bound default framebuffer.
	pub fn render(&self, w: i32, h: i32) {
		unsafe {
			let mut fbo = OpenGlFbo { fbo: 0, w, h, internal_format: 0 };
			let mut flip: c_int = 1;
			let mut params = [
				RenderParam { kind: PARAM_OPENGL_FBO, data: &mut fbo as *mut _ as *mut c_void },
				RenderParam { kind: PARAM_FLIP_Y, data: &mut flip as *mut _ as *mut c_void },
				RenderParam { kind: PARAM_INVALID, data: ptr::null_mut() },
			];
			mpv_render_context_render(self.render, params.as_mut_ptr());
		}
	}
}

impl Drop for Player {
	fn drop(&mut self) {
		unsafe {
			mpv_render_context_free(self.render);
			mpv_terminate_destroy(self.handle);
		}
	}
}
