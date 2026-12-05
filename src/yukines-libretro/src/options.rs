use std::ffi::{c_char, c_void, CStr, CString};

use crate::sys::*;

pub const KEYS: &[&[u8]] = &[
    b"yukines_region\0",
    b"yukines_initial_ram\0",
    b"yukines_overclock\0",
    b"yukines_fds_write_protect\0",
    b"yukines_palette\0",
    b"yukines_unlimited_sprites\0",
    b"yukines_overscan_h\0",
    b"yukines_overscan_v\0",
    b"yukines_aspect_ratio\0",
    b"yukines_audio_stereo\0",
    b"yukines_stereo_delay_ms\0",
    b"yukines_expansion_audio\0",
    b"yukines_swap_duty_cycles\0",
    b"yukines_reverse_dmc_bits\0",
    b"yukines_fourscore\0",
    b"yukines_turbo_period\0",
];

#[derive(Clone, Debug)]
pub struct CoreOptions {
    pub region: String,
    pub initial_ram: String,
    pub overclock: i32,
    pub fds_write_protect: bool,
    pub palette: String,
    pub unlimited_sprites: bool,
    pub overscan_h: usize,
    pub overscan_v: usize,
    pub aspect_ratio: String,
    pub stereo: bool,
    pub stereo_delay_ms: i32,
    pub expansion_audio: bool,
    pub swap_duty_cycles: bool,
    pub reverse_dmc_bits: bool,
    pub fourscore: String,
    pub turbo_period: u32,
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self {
            region: "auto".to_string(),
            initial_ram: "00".to_string(),
            overclock: 0,
            fds_write_protect: false,
            palette: "default".to_string(),
            unlimited_sprites: false,
            overscan_h: 0,
            overscan_v: 8,
            aspect_ratio: "4:3".to_string(),
            stereo: false,
            stereo_delay_ms: 15,
            expansion_audio: true,
            swap_duty_cycles: false,
            reverse_dmc_bits: false,
            fourscore: "auto".to_string(),
            turbo_period: 4,
        }
    }
}

impl CoreOptions {
    pub fn read(environment: retro_environment_t) -> Self {
        let mut options = Self::default();
        for key in KEYS {
            let Some(value) = variable(environment, key) else {
                continue;
            };
            match *key {
                b"yukines_region\0" => options.region = value,
                b"yukines_initial_ram\0" => options.initial_ram = value,
                b"yukines_overclock\0" => options.overclock = value.parse().unwrap_or(0),
                b"yukines_fds_write_protect\0" => options.fds_write_protect = value == "enabled",
                b"yukines_palette\0" => options.palette = value,
                b"yukines_unlimited_sprites\0" => options.unlimited_sprites = value == "enabled",
                b"yukines_overscan_h\0" => options.overscan_h = value.parse().unwrap_or(0),
                b"yukines_overscan_v\0" => options.overscan_v = value.parse().unwrap_or(8),
                b"yukines_aspect_ratio\0" => options.aspect_ratio = value,
                b"yukines_audio_stereo\0" => options.stereo = value == "enabled",
                b"yukines_stereo_delay_ms\0" => {
                    options.stereo_delay_ms = value.parse().unwrap_or(15)
                }
                b"yukines_expansion_audio\0" => options.expansion_audio = value != "disabled",
                b"yukines_swap_duty_cycles\0" => options.swap_duty_cycles = value == "enabled",
                b"yukines_reverse_dmc_bits\0" => options.reverse_dmc_bits = value == "enabled",
                b"yukines_fourscore\0" => options.fourscore = value,
                b"yukines_turbo_period\0" => options.turbo_period = value.parse().unwrap_or(4),
                _ => {}
            }
        }
        options.overscan_h = options.overscan_h.min(8);
        options.overscan_v = options.overscan_v.min(8);
        options.turbo_period = options.turbo_period.max(2);
        options
    }
}

fn variable(environment: retro_environment_t, key: &'static [u8]) -> Option<String> {
    let environment = environment?;
    let mut variable = retro_variable {
        key: key.as_ptr().cast::<c_char>(),
        value: std::ptr::null(),
    };
    let present = unsafe {
        environment(
            RETRO_ENVIRONMENT_GET_VARIABLE,
            (&mut variable as *mut retro_variable).cast::<c_void>(),
        )
    };
    if !present || variable.value.is_null() {
        return None;
    }
    Some(
        unsafe { CStr::from_ptr(variable.value) }
            .to_string_lossy()
            .into_owned(),
    )
}

pub fn register(environment: retro_environment_t) {
    let Some(environment) = environment else {
        return;
    };
    let mut version: u32 = 0;
    let has_version = unsafe {
        environment(
            RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION,
            (&mut version as *mut u32).cast::<c_void>(),
        )
    };
    if !has_version {
        version = 0;
    }

    let mut categories = option_categories();
    let mut definitions_v2 = option_definitions_v2();

    if version >= 2 {
        let mut options = retro_core_options_v2 {
            categories: categories.as_mut_ptr(),
            definitions: definitions_v2.as_mut_ptr(),
        };
        // Per libretro.h, a `false` return here only means categories are
        // disabled/unsupported by the frontend while the options themselves
        // are still registered — do not re-register via V1.
        unsafe {
            environment(
                RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2,
                (&mut options as *mut retro_core_options_v2).cast::<c_void>(),
            );
        }
        return;
    }

    if version >= 1 {
        let mut definitions_v1 = option_definitions_v1(&definitions_v2);
        unsafe {
            environment(
                RETRO_ENVIRONMENT_SET_CORE_OPTIONS,
                definitions_v1.as_mut_ptr().cast::<c_void>(),
            );
        }
        return;
    }

    register_legacy_variables(environment, &definitions_v2);
}

fn register_legacy_variables(
    environment: unsafe extern "C" fn(u32, *mut c_void) -> bool,
    definitions: &[retro_core_option_v2_definition],
) {
    let mut strings = Vec::with_capacity(definitions.len());
    for definition in definitions {
        if definition.key.is_null() {
            break;
        }
        let key = unsafe { CStr::from_ptr(definition.key) };
        let desc = unsafe { CStr::from_ptr(definition.desc) }
            .to_string_lossy()
            .into_owned();
        let default = unsafe { CStr::from_ptr(definition.default_value) }
            .to_string_lossy()
            .into_owned();
        let mut values = vec![default.clone()];
        for value in &definition.values {
            if value.value.is_null() {
                break;
            }
            let value = unsafe { CStr::from_ptr(value.value) }
                .to_string_lossy()
                .into_owned();
            if value != default {
                values.push(value);
            }
        }
        strings.push((
            key.to_owned(),
            CString::new(format!("{desc}; {}", values.join("|"))).unwrap_or_default(),
        ));
    }
    let mut variables: Vec<retro_variable> = strings
        .iter()
        .map(|(key, value)| retro_variable {
            key: key.as_ptr(),
            value: value.as_ptr(),
        })
        .collect();
    variables.push(retro_variable {
        key: std::ptr::null(),
        value: std::ptr::null(),
    });
    unsafe {
        environment(
            RETRO_ENVIRONMENT_SET_VARIABLES,
            variables.as_mut_ptr().cast::<c_void>(),
        );
    }
}

fn option_categories() -> Vec<retro_core_option_v2_category> {
    vec![
        retro_core_option_v2_category {
            key: c"system".as_ptr(),
            desc: c"System".as_ptr(),
            info: c"Region, initial RAM, overclocking, and FDS settings.".as_ptr(),
        },
        retro_core_option_v2_category {
            key: c"video".as_ptr(),
            desc: c"Video".as_ptr(),
            info: c"Palette, sprite limit, overscan, and aspect ratio.".as_ptr(),
        },
        retro_core_option_v2_category {
            key: c"audio".as_ptr(),
            desc: c"Audio".as_ptr(),
            info: c"Stereo mixing, expansion audio, and APU quirks.".as_ptr(),
        },
        retro_core_option_v2_category {
            key: c"input".as_ptr(),
            desc: c"Input".as_ptr(),
            info: c"Four Score and turbo button cadence.".as_ptr(),
        },
        retro_core_option_v2_category {
            key: std::ptr::null(),
            desc: std::ptr::null(),
            info: std::ptr::null(),
        },
    ]
}

fn option_definitions_v2() -> Vec<retro_core_option_v2_definition> {
    let mut defs = vec![
        definition_v2(
            KEYS[0],
            b"Region\0",
            b"system\0",
            &[b"auto\0", b"ntsc\0", b"pal\0", b"dendy\0"],
            b"auto\0",
        ),
        definition_v2(
            KEYS[1],
            b"Initial RAM\0",
            b"system\0",
            &[b"00\0", b"ff\0", b"random\0"],
            b"00\0",
        ),
        definition_v2(
            KEYS[2],
            b"Overclock extra lines\0",
            b"system\0",
            &[b"0\0", b"50\0", b"100\0", b"200\0", b"400\0"],
            b"0\0",
        ),
        definition_v2(
            KEYS[3],
            b"FDS write protect\0",
            b"system\0",
            &[b"disabled\0", b"enabled\0"],
            b"disabled\0",
        ),
        definition_v2(
            KEYS[4],
            b"Palette\0",
            b"video\0",
            &[
                b"default\0",
                b"sony_cxa2025\0",
                b"fbx_nostalgia\0",
                b"fbx_yuv\0",
                b"monochrome\0",
                b"green\0",
                b"custom\0",
            ],
            b"default\0",
        ),
        definition_v2(
            KEYS[5],
            b"Unlimited sprites\0",
            b"video\0",
            &[b"disabled\0", b"enabled\0"],
            b"disabled\0",
        ),
        definition_v2(
            KEYS[6],
            b"Horizontal overscan\0",
            b"video\0",
            &[b"0\0", b"8\0"],
            b"0\0",
        ),
        definition_v2(
            KEYS[7],
            b"Vertical overscan\0",
            b"video\0",
            &[b"0\0", b"8\0"],
            b"8\0",
        ),
        definition_v2(
            KEYS[8],
            b"Aspect ratio\0",
            b"video\0",
            &[b"4:3\0", b"8:7\0", b"auto\0"],
            b"4:3\0",
        ),
        definition_v2(
            KEYS[9],
            b"Stereo audio\0",
            b"audio\0",
            &[b"disabled\0", b"enabled\0"],
            b"disabled\0",
        ),
        definition_v2(
            KEYS[10],
            b"Stereo delay (ms)\0",
            b"audio\0",
            &[b"0\0", b"5\0", b"10\0", b"15\0", b"20\0"],
            b"15\0",
        ),
        definition_v2(
            KEYS[11],
            b"Expansion audio\0",
            b"audio\0",
            &[b"enabled\0", b"disabled\0"],
            b"enabled\0",
        ),
        definition_v2(
            KEYS[12],
            b"Swap duty cycles\0",
            b"audio\0",
            &[b"disabled\0", b"enabled\0"],
            b"disabled\0",
        ),
        definition_v2(
            KEYS[13],
            b"Reverse DMC bits\0",
            b"audio\0",
            &[b"disabled\0", b"enabled\0"],
            b"disabled\0",
        ),
        definition_v2(
            KEYS[14],
            b"Four Score\0",
            b"input\0",
            &[b"auto\0", b"enabled\0", b"disabled\0"],
            b"auto\0",
        ),
        definition_v2(
            KEYS[15],
            b"Turbo period (frames)\0",
            b"input\0",
            &[b"2\0", b"4\0", b"6\0", b"8\0"],
            b"4\0",
        ),
    ];
    defs.push(empty_definition_v2());
    defs
}

fn option_definitions_v1(
    definitions: &[retro_core_option_v2_definition],
) -> Vec<retro_core_option_definition> {
    let mut out = Vec::with_capacity(definitions.len());
    for def in definitions {
        if def.key.is_null() {
            break;
        }
        out.push(retro_core_option_definition {
            key: def.key,
            desc: def.desc,
            info: def.info,
            values: def.values,
            default_value: def.default_value,
        });
    }
    out.push(retro_core_option_definition {
        key: std::ptr::null(),
        desc: std::ptr::null(),
        info: std::ptr::null(),
        values: [empty_option_value(); RETRO_NUM_CORE_OPTION_VALUES_MAX],
        default_value: std::ptr::null(),
    });
    out
}

fn empty_option_value() -> retro_core_option_value {
    retro_core_option_value {
        value: std::ptr::null(),
        label: std::ptr::null(),
    }
}

fn empty_definition_v2() -> retro_core_option_v2_definition {
    retro_core_option_v2_definition {
        key: std::ptr::null(),
        desc: std::ptr::null(),
        desc_categorized: std::ptr::null(),
        info: std::ptr::null(),
        info_categorized: std::ptr::null(),
        category_key: std::ptr::null(),
        values: [empty_option_value(); RETRO_NUM_CORE_OPTION_VALUES_MAX],
        default_value: std::ptr::null(),
    }
}

fn definition_v2(
    key: &'static [u8],
    desc: &'static [u8],
    category_key: &'static [u8],
    values: &[&'static [u8]],
    default: &'static [u8],
) -> retro_core_option_v2_definition {
    let mut raw_values = [empty_option_value(); RETRO_NUM_CORE_OPTION_VALUES_MAX];
    for (target, value) in raw_values.iter_mut().zip(values.iter()) {
        *target = retro_core_option_value {
            value: value.as_ptr().cast::<c_char>(),
            label: std::ptr::null(),
        };
    }
    retro_core_option_v2_definition {
        key: key.as_ptr().cast::<c_char>(),
        desc: desc.as_ptr().cast::<c_char>(),
        desc_categorized: desc.as_ptr().cast::<c_char>(),
        info: std::ptr::null(),
        info_categorized: std::ptr::null(),
        category_key: category_key.as_ptr().cast::<c_char>(),
        values: raw_values,
        default_value: default.as_ptr().cast::<c_char>(),
    }
}
