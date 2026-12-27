//! "Mark This Moment": what a report would not tell later about a fault nobody can look at now.
use crate::*;

fn first_words(path: &str, words: usize) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let found: Vec<_> = text.split_whitespace().take(words).collect();
    (!found.is_empty()).then(|| found.join(" "))
}

impl Runtime {
    pub(crate) fn mark_moment(&mut self) {
        let sink = match &self.model.output {
            AudioOutput::Bluetooth(address) => self.bt_state.playback_pcm(address).ok(),
            AudioOutput::Wired => None,
        };
        let songs = self.model.queue.len();
        self.log.emit(
            Level::Warn,
            "diagnostics",
            "moment_marked",
            "The listener marked this moment",
            None,
            json!({
                "playback":self.model.playback,
                "song_ms":self.model.position_ms,
                "position":(self.model.queue_position + 1).min(songs),
                "songs":songs,
                "bluetooth":matches!(self.model.output, AudioOutput::Bluetooth(_)),
                "codec":sink.as_ref().and_then(|s| s.codec.clone()),
                "rate":sink.as_ref().and_then(|s| s.rate),
                "running":sink.as_ref().and_then(|s| s.running),
                "xruns":self.log.metric("audio_xruns"),
                "decoder_stalls":self.log.metric("decoder_stalls"),
                "wifi_on":self.wifi_state.enabled,
                "wifi":self.wifi_state.state,
                "screen_off":self.model.screen_off,
                "battery":self.model.platform.battery.percent,
                "load":first_words("/proc/loadavg", 3),
                "cpu_khz":first_words("/sys/devices/system/cpu/cpufreq/policy0/scaling_cur_freq", 1),
            }),
        );
        self.tell("Moment marked");
        self.dirty.mark_render();
    }
}
