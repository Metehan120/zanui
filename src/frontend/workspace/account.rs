use super::{Message, Workspace, persistence::Write};
use crate::frontend::i18n::tr;
use crate::frontend::request_timeout::{run, run_background};
use eframe::egui;
use zanui::backend::{account::SavedAccount, community::AccountClient};

impl Workspace {
    pub(super) fn restore_account(&mut self, profile: SavedAccount) -> Result<(), String> {
        let client = AccountClient::new(&profile.access_token)?;
        self.library.bind_owner(profile.viewer.id)?;
        if self.viewer.as_ref().map(|viewer| viewer.id) != Some(profile.viewer.id) {
            self.reset_private_notifications();
        }
        self.client = Some(client);
        self.viewer = Some(profile.viewer);
        self.client_id = profile.client_id;
        self.account_remembered = true;
        self.account_needs_verification = true;
        self.profile_refresh_pending = true;
        self.account_error = None;
        self.account_storage_error = None;
        self.reset_periodic_schedule(std::time::Instant::now());
        self.account_notice = tr!(restored_your_saved_anilist_profile).into();
        self.persist();
        Ok(())
    }

    pub(in crate::frontend) fn profile_refresh_available(&self) -> bool {
        self.ready
            && self.client.is_some()
            && self.viewer.is_some()
            && !self.account_busy
            && !self.profile_busy
    }

    pub(in crate::frontend) fn profile_refresh_busy(&self) -> bool {
        self.profile_busy
    }

    pub(in crate::frontend) fn refresh_profile(&mut self, ctx: &egui::Context) {
        if !self.profile_refresh_available() {
            return;
        }
        let client = self.client.clone().unwrap();
        let owner = self.viewer.as_ref().unwrap().id;
        let epoch = self.epoch;
        self.profile_refresh_pending = false;
        self.profile_busy = true;
        self.account_error = None;
        self.account_notice = tr!(refreshing_your_anilist_profile).into();
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.profile_task = Some(self.runtime.spawn(async move {
            let result = run_background(client.viewer()).await;
            let _ = sender.send(Message::ProfileRefreshed {
                epoch,
                owner,
                result,
            });
            ctx.request_repaint();
        }));
    }

    pub(super) fn persist_account(&mut self, profile: Option<SavedAccount>) {
        self.account_remembered = false;
        self.account_storage_pending = true;
        self.account_storage_error = None;
        if self.writes.as_ref().is_none_or(|writer| {
            writer
                .send(Write::Account {
                    epoch: self.epoch,
                    profile,
                })
                .is_err()
        }) {
            self.account_storage_pending = false;
            let error = tr!(account_storage_is_unavailable_a_saved_sign);
            self.notifications
                .push(tr!(account_storage_error), error.into());
            self.account_storage_error = Some(error.into());
        }
    }

    pub(super) fn connect(&mut self, ctx: &egui::Context) {
        if self.account_busy || !self.ready {
            return;
        }
        let input = std::mem::take(&mut self.token);
        let token = match access_token(input.as_str()) {
            Ok(token) => super::Token::new(token),
            Err(error) => {
                self.notifications.push(tr!(account_error), error.clone());
                self.account_error = Some(error);
                return;
            }
        };
        let client = match AccountClient::new(&token) {
            Ok(client) => client,
            Err(error) => {
                self.notifications.push(tr!(account_error), error.clone());
                self.account_error = Some(error);
                return;
            }
        };
        self.reset_private_notifications();
        self.epoch += 1;
        if let Some(task) = self.profile_task.take() {
            task.abort();
        }
        self.profile_busy = false;
        self.profile_refresh_pending = false;
        let epoch = self.epoch;
        self.account_busy = true;
        self.account_error = None;
        self.account_notice = tr!(verifying_your_anilist_account).into();
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.account_task = Some(self.runtime.spawn(async move {
            let result = run(client.viewer())
                .await
                .map(|viewer| (client, viewer, token.into()));
            let _ = sender.send(Message::Connected { epoch, result });
            ctx.request_repaint();
        }));
    }

    pub(super) fn disconnect(&mut self) {
        self.reset_private_notifications();
        self.epoch += 1;
        if let Some(task) = self.account_task.take() {
            task.abort();
        }
        if let Some(task) = self.profile_task.take() {
            task.abort();
        }
        self.profile_busy = false;
        self.profile_refresh_pending = false;
        self.client = None;
        self.viewer = None;
        self.account_needs_verification = false;
        self.account_busy = false;
        self.sync_due = None;
        self.sync_not_before = None;
        self.sync_requested = None;
        self.restore_requested = None;
        self.restore_in_flight.clear();
        self.periodic_sync_due = None;
        self.token.zeroize();
        self.account_error = None;
        self.account_notice = tr!(signed_out_removing_saved_sign_in_your).into();
        self.persist_account(None);
    }

    pub(super) fn sync_with_removed(&mut self, ctx: &egui::Context, push: bool) {
        if !self.ready || self.client.is_none() || self.viewer.is_none() {
            return;
        }
        self.restore_requested = Some(self.library.removed.clone());
        self.sync(ctx, push);
    }

    pub(super) fn sync(&mut self, ctx: &egui::Context, push: bool) {
        if !self.ready {
            return;
        }
        let (Some(client), Some(viewer)) = (self.client.clone(), &self.viewer) else {
            return;
        };
        let user_id = viewer.id;
        let now = std::time::Instant::now();
        if self.account_busy || self.sync_not_before.is_some_and(|next| next > now) {
            let due = self
                .sync_not_before
                .filter(|next| *next > now)
                .unwrap_or(now + super::SYNC_COOLDOWN);
            self.sync_requested = Some(self.sync_requested.unwrap_or(false) || push);
            self.schedule_sync(self.sync_due.map_or(due, |existing| existing.max(due)));
            ctx.request_repaint_after(due.saturating_duration_since(now));
            return;
        }
        if let Err(error) = self.library.bind_owner(user_id) {
            self.notifications.push(tr!(account_error), error.clone());
            self.account_error = Some(error);
            return;
        }
        let entries: Vec<_> = self
            .library
            .entries
            .iter()
            .filter(|entry| push && entry.pending_sync())
            .cloned()
            .collect();
        self.restore_in_flight = self.restore_requested.take().unwrap_or_default();
        self.notifications.sync_started(push);
        self.sync_progress = (0, entries.len());
        self.account_busy = true;
        self.account_error = None;
        self.sync_due = None;
        self.sync_requested = None;
        self.account_notice = if push {
            tr!(uploading_local_edits_then_pulling_your_anilist)
        } else {
            tr!(pulling_anilist_anime_and_manga_pending_local)
        }
        .into();
        let epoch = self.epoch;
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        let verify_owner = self.account_needs_verification;
        self.account_task = Some(self.runtime.spawn(async move {
            let result = async {
                if verify_owner {
                    run(client.verify_owner(user_id)).await?;
                }
                for entry in entries {
                    // Recheck on the UI thread just before starting each request:
                    // exclusions, removals and newer edits invalidate queued snapshots.
                    let (reply, allowed) = tokio::sync::oneshot::channel();
                    sender
                        .send(Message::UploadRequested {
                            epoch,
                            id: entry.media_id,
                            revision: entry.revision,
                            reply,
                        })
                        .map_err(|_| "Workspace closed".to_owned())?;
                    ctx.request_repaint();
                    if !allowed.await.unwrap_or(false) {
                        continue;
                    }
                    run(client.save_entry(&entry)).await?;
                    let _ = sender.send(Message::Uploaded {
                        epoch,
                        id: entry.media_id,
                        revision: entry.revision,
                    });
                    ctx.request_repaint();
                }
                run(client.list(user_id)).await
            }
            .await;
            let _ = sender.send(Message::Synced { epoch, result });
            ctx.request_repaint();
        }));
    }
}

pub(super) fn access_token(input: &str) -> Result<String, String> {
    let input = input.trim();
    if input.contains("://") {
        let url =
            reqwest::Url::parse(input).map_err(|_| tr!(invalid_authorization_redirect_url))?;
        let fragment = url
            .fragment()
            .ok_or(tr!(redirect_url_does_not_contain_an_access))?;
        let params = reqwest::Url::parse(&format!("https://localhost/?{fragment}"))
            .map_err(|_| tr!(invalid_authorization_fragment))?;
        params
            .query_pairs()
            .find(|(key, _)| key == "access_token")
            .map(|(_, token)| token.into_owned())
            .filter(|token| !token.is_empty())
            .ok_or_else(|| tr!(redirect_url_does_not_contain_an_access).into())
    } else if input.is_empty() {
        Err(tr!(paste_an_anilist_token_first).into())
    } else {
        Ok(input.into())
    }
}
