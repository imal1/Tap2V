use super::*;
use std::collections::VecDeque;
use tap2v_sync::{Identity, PORT, Peer, Service, Settings, Status};

#[derive(Default)]
pub(super) struct Network {
    pub settings: Settings,
    service: Option<Service>,
    pub log: VecDeque<(i64, Status)>,
    pub changed: bool,
    pub account_lost: bool,
    pub last_sync: i64,
    dirty: bool,
    pending: Option<String>,
}
fn current_account() -> Option<String> {
    platform::invoke::<String>("cloud-account", &json!({}))
        .ok()
        .filter(|s| !s.is_empty())
}

fn authorize(expected: Option<&str>, read: impl FnOnce(&str) -> Option<String>) -> bool {
    expected
        .filter(|s| !s.is_empty())
        .is_some_and(|saved| read(saved).as_deref() == Some(saved))
}
impl Network {
    pub fn load(db: &Library, demo: bool) -> Self {
        let mut value = Self::default();
        if !demo {
            value.last_sync = db.get("last_sync").ok().flatten().unwrap_or_default();
            value.settings = db.get("network").ok().flatten().unwrap_or_default();
            if value.restart(db).is_err() {
                value.log.push_front((now_ms(), Status::Retry));
            }
        }
        value
    }
    fn restart(&mut self, db: &Library) -> Result<()> {
        self.service.take();
        if self.settings.cloud
            && !authorize(
                db.get::<String>("icloud_account").ok().flatten().as_deref(),
                |saved| platform::invoke("cloud-account", &json!({"expected": saved})).ok(),
            )
        {
            self.settings.cloud = false;
            self.log.push_front((now_ms(), Status::CloudAccountChanged));
            db.set("network", &self.settings)?;
        }
        if self.settings.cloud || self.settings.lan {
            let me = Identity::load(db)?;
            self.service = Some(Service::start(
                db.dir().into(),
                me,
                self.settings.clone(),
                platform::cloud_dir,
                platform::cloud_allowed,
                || platform::tap2v_wake(),
            ));
        }
        Ok(())
    }
    pub fn clear_log(&mut self, db: &Library) -> Result<()> {
        db.set("last_sync", &0i64)?;
        self.log.clear();
        self.dirty = false;
        self.last_sync = 0;
        Ok(())
    }
    pub fn persist_status(&mut self, db: &Library) {
        if self.dirty
            && now_ms().saturating_sub(self.last_sync) >= 500
            && db.set("last_sync", &self.last_sync).is_ok()
        {
            self.dirty = false;
        }
    }
    pub fn poll(&mut self) -> bool {
        self.changed = false;
        let Some(service) = &self.service else {
            return false;
        };
        let mut update = false;
        while let Some(status) = service.poll() {
            if let Status::Changed(n) = status {
                self.changed = true;
                self.last_sync = now_ms();
                self.dirty = true;
                if let Some((time, Status::Changed(total))) = self.log.front_mut()
                    && self.last_sync.saturating_sub(*time) < 2000
                {
                    *time = self.last_sync;
                    *total = total.saturating_add(n);
                    update = true;
                    continue;
                }
            }
            self.account_lost |= status == Status::CloudAccountChanged;
            if self.log.front().is_some_and(|(_, v)| *v == status) {
                if let Some((time, _)) = self.log.front_mut() {
                    *time = now_ms();
                }
            } else {
                self.log.push_front((now_ms(), status));
                self.log.truncate(20);
            }
            update = true;
        }
        update
    }
}
impl Panel {
    pub(super) fn sync_text(&self, s: Status) -> String {
        match s {
            Status::Listening => self.t("已启动局域网监听", "Listening on LAN").into(),
            Status::Connected => self.t("设备已连接", "Device connected").into(),
            Status::Retry => self.t("设备离线，正在重试", "Offline, retrying").into(),
            Status::CloudAccountChanged => self
                .t(
                    "账号已更改或不可用，iCloud 同步已关闭",
                    "Account changed or unavailable. iCloud sync is off.",
                )
                .into(),
            Status::CloudReset => self
                .t(
                    "云端数据缺失，上传已暂停。请检查 iCloud 或确认重新同步。",
                    "Cloud store missing. Upload paused. Check iCloud or confirm re-sync.",
                )
                .into(),
            Status::CloudReady => self.t("已连接 iCloud", "iCloud available").into(),
            Status::CloudError => self
                .t(
                    "iCloud 不可用，请检查账户、密钥和签名",
                    "Check iCloud, recovery key and signing",
                )
                .into(),
            Status::Changed(n) => format!("{} · {n}", self.t("记录已交换", "Records exchanged")),
            Status::BindError => self.t("网络端口被占用", "LAN port is busy").into(),
        }
    }
    fn restart_sync(&mut self) -> Result<()> {
        self.db.set("network", &self.network.settings)?;
        if !self.demo {
            self.network.restart(&self.db)?;
        }
        Ok(())
    }
    pub(super) fn toggle_sync(&mut self, key: &str) -> Result<()> {
        if self.demo {
            self.say(self.t("演示模式不连接网络", "Networking disabled in demo"));
            return Ok(());
        }
        let cfg = &mut self.network.settings;
        if key == "lan" {
            cfg.lan = !cfg.lan;
        } else if cfg.cloud {
            cfg.cloud = false;
        } else {
            self.network.pending = current_account();
            if self.network.pending.is_some() {
                self.sheet = Sheet::Confirm(Removal::EnableCloud);
            } else {
                self.say(self.sync_text(Status::CloudError));
            }
            return Ok(());
        }
        self.restart_sync()
    }
    pub(super) fn stop_cloud(&mut self) {
        self.network.account_lost = false;
        if !self.network.settings.cloud && self.network.pending.take().is_none() {
            return;
        }
        self.network.pending = None;
        if matches!(
            self.sheet,
            Sheet::Confirm(Removal::EnableCloud | Removal::Resync)
        ) {
            self.sheet = Sheet::Settings(3);
        }
        self.network.settings.cloud = false;
        self.network.service.take();
        let _ = self.restart_sync();
        self.say(self.sync_text(Status::CloudAccountChanged));
    }
    pub(super) fn cancel_sync(&mut self) {
        self.network.pending = None;
        self.sheet = Sheet::Settings(3);
    }
    pub(super) fn enable_cloud(&mut self) -> Result<()> {
        ensure!(!self.demo, "demo mode");
        if !authorize(self.network.pending.as_deref(), |_| current_account()) {
            self.stop_cloud();
            return Ok(());
        }
        let account = self.network.pending.take().context("missing account")?;
        let previous = self.db.get::<String>("icloud_account")?;
        if previous.as_ref() != Some(&account) {
            tap2v_sync::reset_cloud(&self.db)?;
            self.db.set("icloud_account", &account)?;
        }
        self.network.settings.cloud = true;
        self.sheet = Sheet::Settings(3);
        self.restart_sync()
    }
    pub(super) fn sync_submit(&mut self, form: Form, s: &str) -> Result<()> {
        if form == Form::Peer {
            let me = Identity::load(&self.db)?;
            self.network.settings.pair(&me, Peer::parse(s)?)?;
        } else {
            ensure!(!self.network.settings.cloud, "disable cloud first");
            let key = tap2v_sync::parse_cloud_key(s).context("invalid recovery key")?;
            self.db.set("icloud_key", &key)?;
            self.db.reset_cursor("icloud")?;
        }
        self.restart_sync()
    }
    pub(super) fn sync_action(&mut self, a: Act) -> Result<()> {
        match a {
            Act::CopyCode | Act::CopyCloud => {
                let is_secret = a == Act::CopyCloud;
                let value = if is_secret {
                    tap2v_sync::format_key(&tap2v_sync::cloud_key(&self.db)?)
                } else {
                    Identity::load(&self.db)?.code(PORT)
                };
                let mut c = Capture::text(value);
                c.items[0].formats.push(tap2v_core::Representation {
                    uti: "org.nspasteboard.ConcealedType".into(),
                    data: vec![1],
                });
                self.last = self.native.write(&c)?;
                self.say(if is_secret {
                    self.t(
                        "已复制恢复密钥，请妥善保管",
                        "Recovery key copied. Keep it private.",
                    )
                } else {
                    self.t("配对码已复制", "Pairing code copied")
                });
            }
            Act::ForgetPeer(i) if i < self.network.settings.peers.len() => {
                self.network.settings.peers.remove(i);
                self.restart_sync()?;
            }
            Act::ResetSync if self.sheet != Sheet::Confirm(Removal::Resync) => {
                self.sheet = Sheet::Confirm(Removal::Resync);
            }
            Act::ResetSync => {
                self.sheet = Sheet::Settings(3);
                drop(self.network.service.take());
                if self.network.settings.cloud {
                    tap2v_sync::reset_cloud(&self.db)?;
                }
                if self.network.settings.lan {
                    for peer in &self.network.settings.peers {
                        tap2v_sync::reset_peer(&self.db, peer)?;
                    }
                }
                self.restart_sync()?;
                self.say(self.t("已安排重新同步", "Re-sync scheduled"));
            }
            Act::Sync => self.restart_sync()?,
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::authorize;
    #[test]
    fn cloud_authorization_requires_the_same_nonempty_identity() {
        assert!(!authorize(None, |_| unreachable!()));
        assert!(!authorize(Some(""), |_| unreachable!()));
        assert!(!authorize(Some("profile-a"), |_| None));
        assert!(!authorize(Some("profile-a"), |_| Some(
            "profile-b".to_owned()
        )));
        assert!(authorize(Some("profile-a"), |s| Some(s.to_owned())));
    }
}
