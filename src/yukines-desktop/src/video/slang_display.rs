use super::slang_chain::{
    FrameStep, LayerBlit, LoadTicket, OutputRect, SlangChain, SlangDevice, SlangLoader,
};
use super::wgpu_renderer::PresentContext;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use yukines_desktop::config::{preset_parameter_key, Config, ParameterValues};
use yukines_desktop::ui::shader_parameters::ShaderParameterState;

pub(crate) enum SlangNotice {
    Activated(PathBuf),
    Failed(String),
}

struct Load {
    path: PathBuf,
    ticket: LoadTicket,
    ready: Option<SlangChain>,
}

pub(crate) struct SlangDisplay {
    pub gpu: SlangDevice,
    loader: Option<SlangLoader>,
    blit: Option<LayerBlit>,
    shaders_dir: PathBuf,
    layer_format: wgpu::TextureFormat,
    active: Option<(PathBuf, SlangChain)>,
    generation: u64,
    config_dir: PathBuf,
    overrides: BTreeMap<String, ParameterValues>,
    selection: Option<Load>,
    reset: Option<Load>,
    pub failed: Option<PathBuf>,
    notice: Option<SlangNotice>,
}

impl SlangDisplay {
    pub fn new(context: &PresentContext, shaders_dir: &Path) -> Self {
        Self {
            gpu: SlangDevice::new(context),
            loader: None,
            blit: None,
            shaders_dir: shaders_dir.to_owned(),
            layer_format: context.surface_format(),
            active: None,
            generation: 0,
            config_dir: PathBuf::new(),
            overrides: BTreeMap::new(),
            selection: None,
            reset: None,
            failed: None,
            notice: None,
        }
    }

    pub fn active_path(&self) -> Option<&Path> {
        self.active.as_ref().map(|(path, _)| path.as_path())
    }

    pub fn generation(&self) -> Option<u64> {
        self.active.as_ref().map(|_| self.generation)
    }

    pub fn has_parameters(&self) -> bool {
        self.active.as_ref().is_some_and(|(_, chain)| {
            chain.parameter_specs().any(|spec| spec.track().is_some())
        })
    }

    pub fn parameter_editor(&self) -> Option<ShaderParameterState> {
        let (path, chain) = self.active.as_ref().filter(|_| self.has_parameters())?;
        Some(ShaderParameterState::new(
            path.clone(), self.generation, chain.is_temporal(),
            chain.parameter_specs().cloned(), &chain.parameter_values(),
        ))
    }

    pub fn preview_parameters(&self, state: &ShaderParameterState) -> bool {
        if !state.is_bound_to(self.generation()) {
            return false;
        }
        let (_, chain) = self.active.as_ref().expect("active editor");
        chain.set_parameter_values(&state.values());
        true
    }

    pub fn parameter_config(&mut self, config: &Config, dir: &Path) {
        self.config_dir = dir.to_owned();
        self.overrides = config.preset_parameter_overrides();
    }

    pub fn select(&mut self, path: PathBuf) -> Result<(), String> {
        self.gpu.check_device()?;
        self.selection = None;
        self.failed = None;
        match self.start_load(path.clone()) {
            Ok(ticket) => self.selection = Some(Load { path, ticket, ready: None }),
            Err(error) => {
                self.gpu.check_device()?;
                self.report_failure(path, error);
            }
        }
        Ok(())
    }

    fn start_load(&mut self, path: PathBuf) -> Result<LoadTicket, String> {
        if self.blit.is_none() {
            self.blit = Some(LayerBlit::for_format(&self.gpu, &self.shaders_dir, self.layer_format)?);
        }
        if self.loader.is_none() {
            self.loader = Some(SlangLoader::start(self.gpu.clone())?);
        }
        self.loader.as_ref().expect("Slang loader started").request(path, None)
    }

    pub fn disable(&mut self) {
        self.selection = None;
        self.reset = None;
        self.active = None;
        self.failed = None;
        self.notice = None;
    }

    pub fn reset_history(&mut self) -> Result<(), String> {
        if self.active.as_ref().is_some_and(|(_, chain)| chain.is_temporal()) {
            self.gpu.check_device()?;
            let (path, chain) = self.active.take().expect("active temporal preset");
            // The runtime has no feedback-clear API. A fresh chain also gives
            // history and feedback their initial sizes without CLEAR_TEXTURE.
            let loader = self.loader.as_ref().expect("active preset has a loader");
            match loader.request(path.clone(), Some(chain.prepared())) {
                Ok(ticket) => self.reset = Some(Load { path, ticket, ready: None }),
                Err(error) => self.report_failure(path, error),
            }
        }
        Ok(())
    }

    pub fn take_notice(&mut self) -> Option<SlangNotice> {
        self.notice.take()
    }

    pub fn poll(&mut self) -> Result<bool, String> {
        self.gpu.check_device()?;
        self.poll_load(false)?;
        self.poll_load(true)?;
        Ok(self.has_ready_load())
    }

    fn poll_load(&mut self, reset: bool) -> Result<(), String> {
        let slot = if reset { &mut self.reset } else { &mut self.selection };
        let Some(load) = slot.as_mut().filter(|load| load.ready.is_none()) else {
            return Ok(());
        };
        match load.ticket.poll() {
            Some(Ok(chain)) => load.ready = Some(chain),
            Some(Err(error)) => {
                self.gpu.check_device()?;
                let path = slot.take().expect("finished load").path;
                self.report_failure(path, error);
            }
            None => {}
        }
        Ok(())
    }

    pub fn has_ready_load(&self) -> bool {
        [&self.selection, &self.reset].into_iter()
            .any(|slot| slot.as_ref().is_some_and(|load| load.ready.is_some()))
    }

    pub fn needs_input(&self, step: FrameStep) -> bool {
        self.has_ready_load() || self.active.as_ref().is_some_and(|(_, chain)| {
            !chain.is_temporal() || !matches!(step, FrameStep::Redraw)
        })
    }

    pub fn input_failed(&mut self, error: String) -> Result<(), String> {
        self.gpu.check_device()?;
        let path = self.selection.take_if(|load| load.ready.is_some())
            .or_else(|| self.reset.take_if(|load| load.ready.is_some()))
            .map(|load| load.path)
            .or_else(|| self.active.take().map(|(path, _)| path));
        if let Some(path) = path {
            self.report_failure(path, error);
        }
        Ok(())
    }

    fn report_failure(&mut self, path: PathBuf, error: String) {
        self.notice = Some(SlangNotice::Failed(format!("{}: {error}", path.display())));
        self.failed = Some(path);
    }

    pub fn render(
        &mut self,
        input: &wgpu::Texture,
        layer: &wgpu::Texture,
        rect: OutputRect,
        step: FrameStep,
        seed: FrameStep,
    ) -> Result<bool, String> {
        for reset in [false, true] {
            let slot = if reset { &mut self.reset } else { &mut self.selection };
            if slot.as_ref().is_some_and(|load| load.ready.is_some()) {
                let load = slot.take().expect("ready load");
                let mut chain = load.ready.expect("ready preset");
                if let Some(overrides) = self.overrides.get(&preset_parameter_key(&self.config_dir, &load.path)) {
                    chain.apply_overrides(overrides);
                }
                let blit = self.blit.as_ref().expect("Slang blit pipeline");
                match chain.render(blit, input, layer, rect, seed) {
                    Ok(_) => {
                        if !reset {
                            self.notice = Some(SlangNotice::Activated(load.path.clone()));
                            self.failed = None;
                            self.reset = None;
                        } else if self.failed.as_ref() == Some(&load.path) {
                            self.failed = None;
                        }
                        self.generation += 1;
                        self.active = Some((load.path, chain));
                        return Ok(true);
                    }
                    Err(error) => {
                        self.gpu.check_device()?;
                        self.report_failure(load.path, error);
                    }
                }
            }
        }
        if let Some((_, chain)) = &mut self.active {
            let blit = self.blit.as_ref().expect("Slang blit pipeline");
            match chain.render(blit, input, layer, rect, step) {
                Ok(_) => return Ok(true),
                Err(error) => {
                    self.gpu.check_device()?;
                    let (path, _) = self.active.take().expect("failed active preset");
                    self.report_failure(path, error);
                }
            }
        }
        Ok(false)
    }
}
