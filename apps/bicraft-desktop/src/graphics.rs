//! How the window is drawn: the graphics interfaces wgpu may use on each system, and on Windows
//! the graphics card, opened ahead of the window (docs/dev/checks.md, "Starting the app, and timing it").
//!
//! Role: load ui (gui)
//!
//! Opening a card loads its driver, the longest step of the start, and Direct3D lists the cards
//! by opening each one. eframe lists them for its report, then wgpu lists them again to choose:
//! [`settings`] chooses from the first list, as wgpu does ([`best`]). [`Ahead`] opens them on a
//! thread of its own from the start of the program: while a card is open, opening it again is
//! immediate, so eframe finds them open once the window is made.

#[cfg(any(windows, test))]
use eframe::wgpu;

/// The cards opened ahead of the window: kept until the window has its own device.
#[derive(Default)]
pub struct Ahead(#[cfg(windows)] Option<std::thread::JoinHandle<Vec<wgpu::Adapter>>>);

/// Chooses what draws the window. Windows: DirectX 12 only, with the FXC shader compiler that
/// ships with Windows, unless `WGPU_BACKEND` / `WGPU_DX12_COMPILER` say otherwise (GL drivers and a
/// stray dxcompiler.dll can fail before the first frame; DeckCraft hit both). Linux: Vulkan only in
/// a Wayland session without libwayland-egl, which wgpu's OpenGL panics without.
pub fn settings(options: &mut eframe::NativeOptions) -> Ahead {
    #[cfg(windows)]
    if options.renderer == eframe::Renderer::Wgpu
        && let eframe::egui_wgpu::WgpuSetup::CreateNew(create) = &mut options.wgpu_options.wgpu_setup
    {
        use wgpu::{Backends, Dx12Compiler};
        create.instance_descriptor.backends = Backends::from_env().unwrap_or(Backends::DX12);
        create.instance_descriptor.backend_options.dx12.shader_compiler =
            Dx12Compiler::from_env().unwrap_or(Dx12Compiler::Fxc);
        let preference = create.power_preference;
        create.native_adapter_selector = Some(std::sync::Arc::new(move |cards, surface| {
            bicraft_env::timings::mark("graphics cards listed");
            let usable = cards
                .iter()
                .filter(|c| surface.is_none_or(|s| c.is_surface_supported(s)));
            best(usable, |c| c.get_info().device_type, preference)
                .cloned()
                .ok_or_else(|| "no graphics card can draw in the window".to_owned())
        }));
        let ask = std::sync::Arc::clone(&create.device_descriptor);
        create.device_descriptor = std::sync::Arc::new(move |card| lighter(ask(card)));
        return Ahead::open(create.clone());
    }
    #[cfg(target_os = "linux")]
    if !crate::window_libs::opengl_loads()
        && let eframe::egui_wgpu::WgpuSetup::CreateNew(create) = &mut options.wgpu_options.wgpu_setup
    {
        create.instance_descriptor.backends = eframe::wgpu::Backends::VULKAN;
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    let _ = options;
    Ahead::default()
}

/// A device for a window of text, charts and a few hundred textures: memory taken in small blocks
/// as it is needed, and a table of 100,000 textures instead of a million, both filled when the
/// device is made.
#[cfg(windows)]
fn lighter(mut device: wgpu::DeviceDescriptor<'static>) -> wgpu::DeviceDescriptor<'static> {
    device.memory_hints = wgpu::MemoryHints::MemoryUsage;
    device.required_limits.max_non_sampler_bindings = 100_000;
    device
}

/// The card wgpu itself would take (`Instance::request_adapter`): by kind, the first of its kind.
#[cfg(any(windows, test))]
fn best<T>(
    cards: impl Iterator<Item = T>,
    kind: impl Fn(&T) -> wgpu::DeviceType,
    preference: wgpu::PowerPreference,
) -> Option<T> {
    use wgpu::{DeviceType, PowerPreference};
    cards.min_by_key(|c| match (preference, kind(c)) {
        (PowerPreference::None, _) => 0,
        (PowerPreference::LowPower, DeviceType::IntegratedGpu) => 0,
        (_, DeviceType::DiscreteGpu) => 1,
        (_, DeviceType::IntegratedGpu) => 2,
        (_, DeviceType::Other) => 3,
        (_, DeviceType::VirtualGpu) => 4,
        (_, DeviceType::Cpu) => 5,
    })
}

impl Ahead {
    /// Opens the cards of `setup`; one that cannot be opened is left for eframe to report.
    #[cfg(windows)]
    fn open(setup: eframe::egui_wgpu::WgpuSetupCreateNew) -> Ahead {
        use std::task::{Context, Poll, Waker};
        let list = move || {
            let backends = setup.instance_descriptor.backends;
            let instance = wgpu::Instance::new(setup.instance_descriptor);
            let mut cards = std::pin::pin!(instance.enumerate_adapters(backends));
            // a native list is ready at the first poll
            let cards = match cards.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
                Poll::Ready(cards) => cards,
                Poll::Pending => Vec::new(),
            };
            bicraft_env::timings::mark("graphics cards opened");
            cards
        };
        let thread = std::thread::Builder::new().name("bicraft-graphics".into());
        Ahead(thread.spawn(list).ok())
    }

    /// Lets the cards go: the window has its own device.
    pub fn done(self) {
        #[cfg(windows)]
        if let Some(cards) = self.0 {
            // a driver that panicked on that thread: eframe opened the card itself
            drop(cards.join());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::{DeviceType, PowerPreference};

    /// Direct3D lists a computer's software renderer too, and may list it first.
    #[test]
    fn the_window_is_drawn_by_the_card_wgpu_would_choose() {
        let best =
            |cards: &[(&'static str, DeviceType)], p| super::best(cards.iter(), |c| c.1, p).map(|c| c.0);
        let laptop = [
            ("software", DeviceType::Cpu),
            ("integrated", DeviceType::IntegratedGpu),
            ("discrete", DeviceType::DiscreteGpu),
            ("second discrete", DeviceType::DiscreteGpu),
        ];
        assert_eq!(best(&laptop, PowerPreference::HighPerformance), Some("discrete"));
        assert_eq!(best(&laptop, PowerPreference::LowPower), Some("integrated"));
        assert_eq!(best(&laptop, PowerPreference::None), Some("software"));
        // a virtual machine has only the software one
        assert_eq!(
            best(laptop.get(..1).unwrap(), PowerPreference::HighPerformance),
            Some("software")
        );
        assert_eq!(best(&[], PowerPreference::HighPerformance), None);
    }
}
