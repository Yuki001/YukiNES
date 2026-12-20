#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#![forbid(unsafe_code)]

const PREFER_GL: bool = false;
include!("app_main.rs");
