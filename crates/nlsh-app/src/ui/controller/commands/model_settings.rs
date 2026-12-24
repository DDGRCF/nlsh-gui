use crate::ui::controller::*;

impl settings::Appearance {
    pub(in crate::ui::controller) fn model_config(&self, base: &AppConfig) -> AppConfig {
        let mut cfg = base.clone();
        if !self.model_enabled {
            cfg.model_path = None;
            cfg.inference_port = None;
        } else if let Some(path) = &self.model_path {
            cfg.model_path = Some(nlsh_core::config::expand_tilde(path));
            cfg.inference_port = None;
            cfg.compat_v8 = path.to_string_lossy().contains("jev-v8");
        }
        if cfg.model_path.as_ref().is_some_and(|path| !path.is_file()) {
            cfg.model_path = None;
        }
        cfg
    }
}

impl CockpitApp {
    pub(in crate::ui::controller) fn load_local(
        cfg: AppConfig,
        tx: mpsc::Sender<AsyncResult>,
        wake: Arc<dyn Fn() + Send + Sync>,
        generation: u64,
        first: Option<mpsc::Receiver<()>>,
        previous: Option<BrainHandle>,
    ) -> BrainHandle {
        BrainHandle::spawn_with(
            move || {
                if let Some(first) = first {
                    first.recv().ok()?;
                }
                // llama.cpp owns process-wide state. Release the previous backend
                // on this worker before initializing its successor.
                if let Some(old) = previous {
                    old.shutdown();
                }
                cfg.model_path.as_ref()?;
                let engine = nlsh_brain::LocalDualEngine::load_panels(&cfg);
                let _ = tx.send(AsyncResult::ModelLoaded(generation, engine.is_ok()));
                wake();
                match engine {
                    Ok(engine) => Some(Box::new(engine)),
                    Err(e) => {
                        tracing::warn!("加载模型失败 {e}");
                        None
                    }
                }
            },
            false,
        )
    }
    pub(in crate::ui::controller) fn switch_model(&mut self) {
        self.cancel_dock_queue();
        self.activate_terminal();
        self.start_model.take();
        self.model_generation += 1;
        self.cfg = self.appearance.model_config(&self.model_base);
        self.model_failed = false;
        self.ui.model_loading = self.cfg.model_path.is_some();
        self.ui.model_available = self.model_enabled();
        let old = self.brain.clone();
        if self.cfg.inference_port.is_some() {
            self.brain = BrainHandle::from_config(&self.cfg).expect("local inference port");
            if let Some(rt) = &self.rt {
                rt.spawn_blocking(move || old.shutdown());
            }
        } else {
            self.brain = Self::load_local(
                self.cfg.clone(),
                self.async_tx.clone(),
                self.wake_cb.clone(),
                self.model_generation,
                None,
                Some(old),
            );
        }
    }
}
