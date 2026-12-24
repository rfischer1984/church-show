//! ndirecv <source-name-part> [SECONDS] — test tool: connects to an NDI source and
//! prints how many video frames arrive each second (and a checksum of the picture,
//! so a change shows). Uses the NDI runtime from OPENPRESENTER_NDI_LIB. With
//! NDIRECV_SAVE=<file.png>, the last frame is saved (see-through parts on gray).
use libloading::{Library, Symbol};
use std::ffi::{CStr, c_char, c_void};

#[repr(C)]
#[derive(Clone, Copy)]
struct Source {
    name: *const c_char,
    url: *const c_char,
}
#[repr(C)]
struct FindCreate {
    show_local: bool,
    groups: *const c_char,
    extra_ips: *const c_char,
}
#[repr(C)]
struct RecvCreate {
    source: Source,
    color_format: i32,
    bandwidth: i32,
    allow_fields: bool,
    name: *const c_char,
}
#[repr(C)]
struct Video {
    xres: i32,
    yres: i32,
    four_cc: u32,
    frame_rate_n: i32,
    frame_rate_d: i32,
    aspect: f32,
    format: i32,
    timecode: i64,
    data: *mut u8,
    stride: i32,
    metadata: *const c_char,
    timestamp: i64,
}

fn main() -> anyhow::Result<()> {
    let want = std::env::args().nth(1).unwrap_or_else(|| "Church Show".into());
    let secs: u64 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(6);
    let lib = unsafe { Library::new(std::env::var("OPENPRESENTER_NDI_LIB")?)? };
    unsafe {
        let init: Symbol<unsafe extern "C" fn() -> bool> = lib.get(b"NDIlib_initialize\0")?;
        anyhow::ensure!(init(), "NDI init failed");
        let fcreate: Symbol<unsafe extern "C" fn(*const FindCreate) -> *mut c_void> = lib.get(b"NDIlib_find_create_v2\0")?;
        let fwait: Symbol<unsafe extern "C" fn(*mut c_void, u32) -> bool> = lib.get(b"NDIlib_find_wait_for_sources\0")?;
        let fget: Symbol<unsafe extern "C" fn(*mut c_void, *mut u32) -> *const Source> = lib.get(b"NDIlib_find_get_current_sources\0")?;
        let rcreate: Symbol<unsafe extern "C" fn(*const RecvCreate) -> *mut c_void> = lib.get(b"NDIlib_recv_create_v3\0")?;
        let capture: Symbol<unsafe extern "C" fn(*mut c_void, *mut Video, *mut c_void, *mut c_void, u32) -> i32> = lib.get(b"NDIlib_recv_capture_v2\0")?;
        let free: Symbol<unsafe extern "C" fn(*mut c_void, *mut Video)> = lib.get(b"NDIlib_recv_free_video_v2\0")?;
        let f = fcreate(&FindCreate { show_local: true, groups: std::ptr::null(), extra_ips: std::ptr::null() });
        let mut src = None;
        for _ in 0..10 {
            fwait(f, 1000);
            let mut n = 0;
            let list = fget(f, &mut n);
            for i in 0..n as usize {
                let s = *list.add(i);
                let name = CStr::from_ptr(s.name).to_string_lossy().into_owned();
                if name.contains(&want) {
                    println!("source: {name}");
                    src = Some(s);
                }
            }
            if src.is_some() {
                break;
            }
        }
        let src = src.ok_or_else(|| anyhow::anyhow!("no NDI source matching {want}"))?;
        let r = rcreate(&RecvCreate { source: src, color_format: 0, bandwidth: 100, allow_fields: false, name: c"ndirecv".as_ptr() });
        let start = std::time::Instant::now();
        let (mut sec, mut count, mut sum) = (0u64, 0, 0u64);
        while start.elapsed().as_secs() < secs {
            let mut v: Video = std::mem::zeroed();
            if capture(r, &mut v, std::ptr::null_mut(), std::ptr::null_mut(), 200) == 1 {
                count += 1;
                let len = (v.stride * v.yres) as usize;
                let d = std::slice::from_raw_parts(v.data, len);
                sum = d.iter().step_by(4099).map(|&b| b as u64).sum();
                if let Ok(path) = std::env::var("NDIRECV_SAVE") {
                    let (w, h) = (v.xres as u32, v.yres as u32);
                    let mut px = Vec::with_capacity((w * h * 3) as usize);
                    for y in 0..h as usize {
                        for x in 0..w as usize {
                            let o = y * v.stride as usize + x * 4;
                            let a = d[o + 3] as u32;
                            for c in [2, 1, 0] {
                                px.push(((d[o + c] as u32 * a + 64 * (255 - a)) / 255) as u8);
                            }
                        }
                    }
                    image::RgbImage::from_raw(w, h, px).unwrap().save(&path)?;
                    if count == 1 {
                        println!("frame {w}x{h}, fourcc {:08x}, aspect {}", v.four_cc, v.aspect);
                    }
                }
                free(r, &mut v);
            }
            let s = start.elapsed().as_secs();
            if s != sec {
                println!("second {sec}: {count} frames, picture checksum {sum}");
                sec = s;
                count = 0;
            }
        }
    }
    Ok(())
}
