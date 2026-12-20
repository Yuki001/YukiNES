//! Native presentation policy. Only wgpu descriptor types are needed here.
//! Device ownership, shader evaluation and frame history stay with the renderer.
use crate::{backend, host::GameWindow, skin::SkinWindow};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::{marker::PhantomData, num::NonZeroIsize, rc::Rc};
use wgpu_types as wgpu;

/// Identity of a game viewport in physical pixels. This cannot be substituted
/// for a top-level window, and must only be resolved on the hosting UI thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderTarget(NonZeroIsize, PhantomData<Rc<()>>);

impl GameWindow {
    pub fn render_target(&self) -> RenderTarget {
        RenderTarget::new(self.game_hwnd())
    }
}
impl SkinWindow {
    pub fn render_target(&self) -> RenderTarget {
        RenderTarget::new(self.render_surface_hwnd())
    }
}

impl RenderTarget {
    fn new(value: isize) -> Self {
        Self(
            NonZeroIsize::new(value).expect("live game viewport"),
            PhantomData,
        )
    }

    pub(crate) fn raw(self) -> isize {
        self.0.get()
    }

    /// wgpu owns this token. Release the surface before dropping the viewport host.
    pub fn surface_handle(
        self,
    ) -> Result<impl HasDisplayHandle + HasWindowHandle + Send + Sync + 'static, String> {
        backend::SurfaceHostHandle::from_hwnd(self.raw())
            .ok_or_else(|| "The render target is no longer available".to_owned())
    }

    pub fn pointer(self) -> Option<((i32, i32), bool)> {
        backend::platform::pointer_client(self.raw())
    }

    pub fn hide_cursor_over(target: Option<Self>) {
        backend::platform::set_game_cursor_hidden(target.map(Self::raw));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuBackend {
    Dx12,
    Metal,
    Gl,
}

impl GpuBackend {
    /// All macOS launchers use the native Metal surface. Windows distributes
    /// separate native and GL executables, even in an all-features build.
    pub const fn for_host(prefer_gl: bool) -> Self {
        if cfg!(target_os = "macos") {
            Self::Metal
        } else if prefer_gl {
            Self::Gl
        } else {
            Self::Dx12
        }
    }

    pub fn matches_adapter(self, actual: wgpu::Backend) -> bool {
        matches!(
            (self, actual),
            (Self::Dx12, wgpu::Backend::Dx12)
                | (Self::Gl, wgpu::Backend::Gl)
                | (Self::Metal, wgpu::Backend::Metal)
        )
    }

    /// Only DX12 uses the explicit CBV/SRV/UAV descriptor heap budget.
    pub fn binding_heap_slots(self, limits: &wgpu::Limits) -> Option<u32> {
        (self == Self::Dx12).then_some(limits.max_non_sampler_bindings)
    }

    pub fn render_when_occluded(self) -> bool {
        self == Self::Metal
    }

    pub fn supports_multiple_samplers(self) -> bool {
        self != Self::Gl
    }

    pub fn preferred_surface_format(self) -> wgpu::TextureFormat {
        match self {
            GpuBackend::Dx12 | GpuBackend::Metal => wgpu::TextureFormat::Bgra8Unorm,
            GpuBackend::Gl => wgpu::TextureFormat::Rgba8Unorm,
        }
    }

    pub fn instance_descriptor(
        self,
        visual_swapchain: bool,
    ) -> Result<wgpu::InstanceDescriptor, String> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        match self {
            GpuBackend::Metal => desc.backends = wgpu::Backends::METAL,
            GpuBackend::Dx12 => {
                desc.backends = wgpu::Backends::DX12;
                desc.backend_options.dx12.presentation_system = if visual_swapchain {
                    wgpu::Dx12SwapchainKind::DxgiFromVisual
                } else {
                    wgpu::Dx12SwapchainKind::DxgiFromHwnd
                };
            }
            GpuBackend::Gl => {
                if visual_swapchain {
                    return Err(
                        "DirectComposition visual swapchain is unsupported on the OpenGL backend"
                            .to_string(),
                    );
                }
                desc.backends = wgpu::Backends::GL;
            }
        }
        Ok(desc)
    }

    pub fn device_limits(self, supported: wgpu::Limits) -> wgpu::Limits {
        match self {
            GpuBackend::Dx12 => wgpu::Limits {
                // wgpu-hal allocates this shader-visible CBV/SRV/UAV heap up front.
                // Keep 4096 slots until the Slang probe can measure workload headroom.
                max_non_sampler_bindings: supported.max_non_sampler_bindings.min(4096),
                ..wgpu::Limits::default()
            },
            // GL reports downlevel or zero limits for features absent on older drivers.
            GpuBackend::Gl | GpuBackend::Metal => supported,
        }
    }

    pub fn device_memory_hints(self) -> wgpu::MemoryHints {
        match self {
            GpuBackend::Dx12 => {
                // Cuts DX12 gpu-allocator initial UPLOAD block from 64 MB -> 4 MB and DEFAULT block
                // from 128 MB -> 4 MB.
                const MB: u64 = 1024 * 1024;
                wgpu::MemoryHints::Manual {
                    suballocated_device_memory_block_size: (4 * MB)..(16 * MB),
                }
            }
            GpuBackend::Gl | GpuBackend::Metal => wgpu::MemoryHints::MemoryUsage,
        }
    }
}
