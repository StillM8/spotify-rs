//! UI bridge for the worker-owned local sleep timer. It never pauses audio itself.
use crate::{
    local_audio::{SleepTimerMode, SleepTimerState},
    state::State,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SleepTimerChoice {
    Minutes(u8),
    EndOfTrack,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TimerView {
    Off,
    Countdown(u32),
    EndOfTrack,
    Finished,
}

impl State {
    pub(crate) fn sleep_timer_available(&self) -> bool {
        let audio = self.local_audio.snapshot();
        self.is_on_device_route() && audio.path.is_some() && !audio.loading
            && (audio.sleep_timer_eligible || matches!(audio.sleep_timer, SleepTimerState::Finished))
    }

    pub(crate) fn sleep_timer_end_available(&self) -> bool {
        let audio = self.local_audio.snapshot();
        self.sleep_timer_available() && audio.sleep_timer_eligible
            && audio.duration.is_some_and(|duration| audio.position < duration)
    }

    pub(crate) fn sleep_timer_view(&self) -> TimerView {
        if !self.sleep_timer_available() {
            return TimerView::Off;
        }
        match self.local_audio.snapshot().sleep_timer {
            SleepTimerState::Off => TimerView::Off,
            SleepTimerState::Countdown { remaining_secs } => TimerView::Countdown(remaining_secs),
            SleepTimerState::EndOfTrack => TimerView::EndOfTrack,
            SleepTimerState::Finished => TimerView::Finished,
        }
    }

    pub(crate) fn open_sleep_timer(&mut self) {
        if self.sleep_timer_available() {
            self.row_menu = None;
            self.queue_panel_open = false;
            self.bookmarks_ui.open = false;
            self.shortcuts_open = false;
            self.sleep_timer_open = !self.sleep_timer_open;
            if self.sleep_timer_open {
                // Keep the moon reachable if this open panel crosses from desktop
                // to the narrower expanded-player controls.
                self.island_open = true;
            }
        }
    }

    pub(crate) fn set_sleep_timer(&mut self, choice: SleepTimerChoice) -> bool {
        if !self.sleep_timer_available() {
            return false;
        }
        let mode = match choice {
            SleepTimerChoice::Minutes(minutes) if matches!(minutes, 15 | 30 | 45 | 60) => {
                SleepTimerMode::Minutes(minutes)
            }
            SleepTimerChoice::EndOfTrack if self.sleep_timer_end_available() => {
                SleepTimerMode::EndOfTrack
            }
            _ => return false,
        };
        let started = self.local_audio.start_sleep_timer(mode);
        if started {
            self.sleep_timer_open = false;
        }
        started
    }

    pub(crate) fn cancel_sleep_timer(&mut self) {
        self.local_audio.cancel_sleep_timer();
        self.sleep_timer_open = false;
    }

    pub(crate) fn poll_sleep_timer_ui(&mut self) -> bool {
        if self.sleep_timer_open && !self.sleep_timer_available() {
            self.sleep_timer_open = false;
            return true;
        }
        false
    }
}
