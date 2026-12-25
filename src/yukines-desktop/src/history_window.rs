use super::*;
use yukines_desktop::ui::history_dialog as viewer;
use yukines_desktop::video_frame::RgbaFrame;

impl Desktop {
    pub(super) fn open_history(&mut self) -> Result<(), String> {
        if self.window_of_kind("History").is_some() {
            return Ok(());
        }
        self.clear_input();
        // Freeze the end of the timeline before querying it. The dialog owns
        // the pause bit after opening and releases it on every close path.
        self.worker.pause.set_bits(pause_bits::MODAL);
        let result = self
            .worker
            .call(|engine| {
                if engine.history.is_empty() {
                    return Err(t("history.empty"));
                }
                Ok(viewer::Viewer::new(
                    engine.history.len(),
                    engine.app.host.target_fps(),
                    engine.history.bytes(),
                ))
            })
            .and_then(|state| self.open_window(BusinessWindow::History(state), None, false));
        let id = match result {
            Ok(id) => id,
            Err(e) => {
                self.worker.pause.clear_bits(pause_bits::MODAL);
                return Err(e);
            }
        };
        self.show_history_frame(id)
    }

    pub(super) fn show_history_frame(&self, id: u32) -> Result<(), String> {
        let Some(window) = self.window_of(id) else {
            return Ok(());
        };
        let BusinessWindow::History(state) = &window.window else {
            return Ok(());
        };
        let Some(native) = &window.native else {
            return Ok(());
        };
        let at = state.position();
        let frame = self.worker.call(move |engine| {
            engine.history.inspect(&mut engine.app.host, at, |host| {
                host.frame_view()
                    .map(RgbaFrame::from)
                    .map_err(|e| e.to_string())
            })
        })?;
        native.set_frame_preview(viewer::PREVIEW, frame.size, &frame.pixels);
        native.set_control_text(viewer::SUMMARY, &state.summary());
        native.set_control_text(viewer::RANGE, &state.range());
        native.set_control_text(viewer::PLAY, &state.play_text());
        native.set_control_enabled(viewer::PREVIOUS, at > 1);
        native.set_control_enabled(viewer::NEXT, at < state.total);
        native.write_values(&state.model);
        Ok(())
    }

    pub(super) fn tick_history(&mut self) -> Result<(), String> {
        if let Some(OpenWindow {
            id,
            window: BusinessWindow::History(state),
            ..
        }) = self.dialogs.last_mut()
        {
            if state.tick() {
                let id = *id;
                self.show_history_frame(id)?;
            }
        }
        Ok(())
    }

    pub(super) fn history_button(&mut self, id: u32, control: u16) -> Result<(), String> {
        let Some(OpenWindow {
            window: BusinessWindow::History(state),
            ..
        }) = self.window_mut(id)
        else {
            return Ok(());
        };
        state.button(control);
        let (start, end) = (state.first - 1, state.last);
        self.show_history_frame(id)?;
        if control == viewer::EXPORT {
            let owner = self.dialog_window(id).ok_or_else(|| t("history.empty"))?;
            if let Some(path) = choose_file_with_all_label(
                owner,
                &t("history.export"),
                &t("movie.native"),
                "*.ymv",
                &t("common.all_files"),
                true,
            )? {
                self.worker.call(move |engine| {
                    engine
                        .history
                        .clip(&mut engine.app.host, start, end)?
                        .save(&path)
                })?;
                self.status = t("history.exported");
            }
        }
        Ok(())
    }

    pub(super) fn movie_command(&mut self, id: u16) -> Result<(), String> {
        if id == ids::MOVIE_STOP {
            self.worker.call(Engine::stop_movie)?;
            self.status = t("movie.stopped");
            self.tips.show(self.status.clone());
            return Ok(());
        }
        let record = id != ids::MOVIE_PLAY;
        let fm2 = matches!(id, ids::MOVIE_FM2 | ids::MOVIE_FM2_ZIP);
        let (title, label, pattern) = match id {
            ids::MOVIE_RECORD => ("movie.record", "movie.native", "*.ymv"),
            ids::MOVIE_FM2 => ("movie.fm2", "movie.standard", "*.fm2"),
            ids::MOVIE_FM2_ZIP => ("movie.fm2_zip", "movie.zip", "*.zip"),
            _ => ("movie.play", "movie.files", "*.ymv;*.fm2;*.zip"),
        };
        if let Some(path) = self.pick(&t(title), &t(label), pattern, record)? {
            if id == ids::MOVIE_FM2_ZIP
                && !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            {
                return Err(t("movie.zip_extension"));
            }
            // Resume before the worker can finish and re-pause a one-frame movie.
            let pause = self.worker.pause.clone();
            self.status = self.worker
                .call(move |engine| {
                    let warning = engine.start_movie(path, record, fm2)?;
                    if !record {
                        pause.clear_bits(pause_bits::USER);
                    }
                    Ok(warning)
                })?
                .unwrap_or_default();
            self.tips.show(t(if record { "movie.recording" } else { "movie.playing" }));
        }
        Ok(())
    }
}
