//! Episodes downloaded by themselves, for the shows the owner chose. This starts only while the
//! screen is on and Wi-Fi is connected anyway. One that has begun may go on in the dark as one
//! begun by hand may; no other follows it there. Sound on Bluetooth headphones stops it: it is fetched
//! again later.
use super::*;

/// How often it is looked whether something can be done, and the rest after a failure.
const LOOK: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_secs(15 * 60);
const TOLD_FOR: Duration = Duration::from_secs(8);

impl Podcasts {
    pub(super) fn take_auto(&mut self, want: &Want) -> bool {
        let before = self.auto.len();
        self.auto.retain(|w| w != want);
        self.auto.len() < before
    }
    /// Only what still runs or waits.
    pub(super) fn forget_auto(&mut self) {
        let mut auto = std::mem::take(&mut self.auto);
        auto.retain(|w| self.is_wanted(w));
        self.auto = auto;
    }
    /// The owner asks for the news now, and is told what came of them.
    pub(super) fn news_are_the_owners(&mut self) {
        self.auto.retain(|w| !matches!(w, Want::News(_)));
    }
    fn drop_waiting_auto(&mut self) {
        let auto = &self.auto;
        self.waiting.retain(|w| !auto.contains(w));
        self.forget_auto();
    }
    fn stop_auto(&mut self, which: impl Fn(&Want) -> bool) {
        let auto = std::mem::take(&mut self.auto);
        let ours = |w: &Want| auto.contains(w) && which(w);
        self.waiting.retain(|w| !ours(w));
        self.opening.take_if(|(w, _)| ours(w));
        if let Some(run) = self.run.as_ref().filter(|r| ours(&r.want)) {
            run.cancel.cancel();
        }
        self.auto = auto;
        self.forget_auto();
    }
}

impl Runtime {
    /// The switch on a show's page.
    pub(super) fn podcast_by_itself(&mut self, show: &str, on: bool) {
        let deletes = self.model.settings.podcasts_delete_played;
        let known = self.subs(|s| {
            s.told |= on && deletes;
            let feed = s.get_mut(show)?;
            feed.auto = on;
            feed.failed.clear();
            Some(())
        });
        if known.is_none() {
            return;
        }
        self.write_podcasts();
        if on {
            PODCASTS.with_borrow_mut(|p| p.auto_at = None);
            self.ui.flash(if deletes {
                "New episodes come over Wi-Fi. Heard ones are deleted after a day."
            } else {
                "New episodes come over Wi-Fi."
            });
            self.ui.notice_until = Some(Instant::now() + TOLD_FOR);
        } else {
            let its = |w: &Want| matches!(w, Want::News(k) | Want::Get(k, _) if k == show);
            PODCASTS.with_borrow_mut(|p| p.stop_auto(its));
        }
    }

    /// The owner stops `want`, or everything: episodes that came by themselves stay away.
    pub(super) fn decline_podcasts(&mut self, want: Option<&Want>) {
        let stopped = PODCASTS.with_borrow(|p| {
            let these = p.auto.iter().filter(|w| want.is_none_or(|one| one == *w));
            these.cloned().collect::<Vec<_>>()
        });
        for want in stopped {
            if let Want::Get(key, number) = want {
                self.subs(|s| s.get_mut(&key).into_iter().for_each(|f| f.decline(number)));
                self.write_podcasts();
            }
        }
    }

    pub(super) fn podcasts_auto_pause(&mut self) {
        PODCASTS.with_borrow_mut(|p| p.auto_at = Some(Instant::now() + PAUSE));
    }

    fn podcasts_battery_low(&self) -> bool {
        self.model.platform.battery.level != reborn_core::platform::LowBattery::Normal
    }
    /// Headphones and Wi-Fi share one radio: their sound comes first.
    fn sound_needs_the_radio(&self) -> bool {
        self.audible() && matches!(self.model.output, AudioOutput::Bluetooth(_))
    }
    /// The owner is at the player and Wi-Fi is there: beginning something costs no waking.
    fn podcasts_may_begin(&self) -> bool {
        !self.model.screen_off
            && !self.sleep_prepared
            && self.power_sleep_at.is_none()
            && self.wifi_connected()
            && self.model.platform.busy.is_none()
            && !self.podcasts_battery_low()
            && !self.sound_needs_the_radio()
    }

    pub(super) fn podcasts_auto_tick(&mut self) {
        let (ours, busy, rests) = PODCASTS.with_borrow_mut(|p| {
            // A show that was removed may have left some behind.
            p.forget_auto();
            let rests = p.scan || p.auto_at.is_some_and(|at| Instant::now() < at);
            (!p.auto.is_empty(), p.busy(), rests)
        });
        if ours {
            // Nor is a network that went waited for.
            if self.podcasts_battery_low() || !self.wifi_connected() || self.sound_needs_the_radio()
            {
                PODCASTS.with_borrow_mut(|p| p.stop_auto(|_| true));
                self.podcasts_auto_pause();
            } else if !self.podcasts_may_begin() {
                PODCASTS.with_borrow_mut(Podcasts::drop_waiting_auto);
            }
            return;
        }
        if busy || rests {
            return;
        }
        PODCASTS.with_borrow_mut(|p| p.auto_at = Some(Instant::now() + LOOK));
        if !self.podcasts_may_begin() || self.model.library.scanning {
            return;
        }
        let clock = || PODCASTS.with_borrow(|p| clock_trusted(&p.places.clock));
        if !self.subs(|s| s.any_auto()) || !clock() {
            return;
        }
        let feeds = self.subs(|s| s.auto_feeds(now()));
        if !feeds.is_empty() {
            self.tidy_podcasts();
            self.podcasts_begin(feeds.into_iter().map(Want::News).collect());
        } else if let Some((show, number)) = self.podcast_that_fits() {
            self.podcasts_begin(vec![Want::Get(show, number)]);
        }
    }
    fn podcast_that_fits(&self) -> Option<(String, u32)> {
        let left = self.subs(|s| s.auto_room());
        self.subs(|s| s.auto_episode(left))?;
        // Only now the storage is asked.
        let root = self.podcast_root().ok()?;
        let free = PODCASTS.with_borrow(|p| p.places.free);
        let used: u64 = self.subs(|s| s.downloads().map(|d| d.bytes).sum());
        let most = room(free(&root).unwrap_or(0), used).min(left);
        self.subs(|s| s.auto_episode(most))
    }
    fn podcasts_begin(&mut self, wants: Vec<Want>) {
        PODCASTS.with_borrow_mut(|p| {
            for want in wants {
                p.auto.push(want.clone());
                p.waiting.push_back(want);
            }
        });
        self.podcasts_party();
        self.show_podcasts();
    }

    /// An episode came by itself, or did not: nothing is said on the screen.
    pub(super) fn podcast_came(
        &mut self,
        show: &str,
        number: u32,
        result: Result<Download, Failure>,
    ) {
        let file = match result {
            Ok(file) => file,
            Err(failure) => {
                self.podcast_failed("episode_not_saved", show, failure);
                if failure == Failure::Exists {
                    // Fetched again it would end the same way.
                    self.subs(|s| s.get_mut(show).into_iter().for_each(|f| f.decline(number)));
                    return self.write_podcasts();
                }
                self.podcasts_auto_pause();
                if !matches!(failure, Failure::Cancelled | Failure::Full) {
                    self.subs(|s| {
                        s.get_mut(show)
                            .into_iter()
                            .for_each(|f| f.did_not_come(number))
                    });
                    self.write_podcasts();
                }
                return;
            }
        };
        let fields = json!({"show": show, "bytes": file.bytes, "by_itself": true});
        self.podcast_log(Level::Info, "episode_saved", fields);
        self.subs(|s| {
            let feed = s.get_mut(show).into_iter();
            let mut episodes = feed.flat_map(|f| &mut f.episodes);
            if let Some(e) = episodes.find(|e| episode_number(e) == number) {
                e.file = Some(Download {
                    at: now(),
                    auto: true,
                    ..file
                });
            }
        });
        self.write_podcasts();
        PODCASTS.with_borrow_mut(|p| {
            p.scan = true;
            p.auto_at = None;
        });
    }
}
