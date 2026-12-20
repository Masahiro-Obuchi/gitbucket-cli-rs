//! Immutable, durable intent reservation: an uncertain request is never resent.
use crate::domain::{
    pull_request::PullRequestSnapshot,
    review_write::{invalid, InlinePosition},
};
use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};

#[derive(Serialize, Deserialize)]
pub(crate) struct Receipt {
    pub fingerprint: String,
    pub before_ids: Vec<u64>,
}

pub(crate) fn digest(value: &impl Serialize) -> Result<String> {
    let bytes = serde_json::to_vec(value)?;
    Ok(ring::digest::digest(&ring::digest::SHA256, &bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn ordinary(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !metadata.file_type().is_symlink()
}

pub(crate) fn reserve(
    key: &str,
    fingerprint: String,
    before_ids: Vec<u64>,
) -> Result<(Receipt, bool)> {
    let dir = crate::config::ensure_config_dir()?.join("review-writes");
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    match builder.create(&dir) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e.into()),
    }
    let metadata = fs::symlink_metadata(&dir)?;
    if !metadata.is_dir() || !ordinary(&metadata) {
        return Err(invalid(
            "Review receipt directory must be an ordinary directory, not a symlink/reparse point.",
        ));
    }
    let path = dir.join(format!("{key}.json"));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    match options.open(&path) {
        Ok(mut file) => {
            let receipt = Receipt {
                fingerprint,
                before_ids,
            };
            file.write_all(&serde_json::to_vec(&receipt)?)?;
            file.sync_all()?;
            #[cfg(unix)]
            {
                std::fs::File::open(&dir)?.sync_all()?;
            }
            Ok((receipt, true))
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(&path)?;
            if !metadata.is_file() || !ordinary(&metadata) {
                return Err(invalid("Refusing a non-regular review receipt."));
            }
            let mut options = OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW);
            }
            let mut bytes = Vec::new();
            options
                .open(&path)?
                .take(1024 * 1024)
                .read_to_end(&mut bytes)?;
            let receipt: Receipt = serde_json::from_slice(&bytes)?;
            if receipt.fingerprint != fingerprint {
                return Err(invalid("This --request-id was already reserved for a different review request. Inspect the earlier result before choosing a new ID."));
            }
            Ok((receipt, false))
        }
        Err(e) => Err(e.into()),
    }
}

const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Handoff {
    pub version: u8,
    pub instance_hash: String,
    pub repository: String,
    pub number: u64,
    pub actor: String,
    pub action: String,
    pub base: String,
    pub head: String,
    pub path: String,
    pub old_line: Option<u64>,
    pub new_line: Option<u64>,
    pub reply_to: Option<u64>,
    pub before_ids: Vec<u64>,
    pub fingerprint: String,
}

impl Handoff {
    pub fn position(&self) -> InlinePosition {
        InlinePosition {
            path: self.path.clone(),
            old_line: self.old_line,
            new_line: self.new_line,
        }
    }

    pub fn check_target(&self, instance: &str, repository: &str, number: u64) -> Result<()> {
        if self.number != number
            || self.repository != repository
            || self.instance_hash != digest(&instance)?
        {
            return Err(invalid(
                "Receipt does not match selected instance, repository or PR.",
            ));
        }
        Ok(())
    }

    pub fn check_comparison(&self, snapshot: &PullRequestSnapshot) -> Result<()> {
        if snapshot.base.as_str() != self.base || snapshot.head.as_str() != self.head {
            return Err(invalid("Saved comparison differs from receipt."));
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        crate::domain::review_write::validate_path(&self.path)?;
        if self.version != 1
            || self.number == 0
            || self.actor.is_empty()
            || self.old_line.or(self.new_line).is_none()
            || self.old_line == Some(0)
            || self.new_line == Some(0)
            || self.before_ids.contains(&0)
            || self.action
                != if self.reply_to.is_some() {
                    "reply"
                } else {
                    "create"
                }
            || self
                .reply_to
                .is_some_and(|id| !self.before_ids.contains(&id))
        {
            return Err(invalid("Invalid or unsupported review receipt."));
        }
        Ok(())
    }

    pub fn save(mut self, path: &std::path::Path, body: &str) -> Result<()> {
        self.validate()?;
        self.fingerprint.clear();
        self.fingerprint = digest(&(&self, body))?;
        let bytes = serde_json::to_vec(&self)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(invalid("Review receipt exceeds 1 MiB."));
        }
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = options.open(path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        #[cfg(unix)]
        fs::File::open(
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new(".")),
        )?
        .sync_all()?;
        Ok(())
    }

    pub fn load(path: &std::path::Path, body: &str) -> Result<Self> {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_file() || !ordinary(&metadata) || metadata.len() > MAX_BYTES {
            return Err(invalid("Expected an ordinary review receipt up to 1 MiB."));
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            use std::os::unix::fs::MetadataExt;
            if metadata.nlink() != 1 {
                return Err(invalid("Refusing linked review receipt."));
            }
        }
        let mut bytes = Vec::new();
        options
            .open(path)?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(invalid("Review receipt exceeds 1 MiB."));
        }
        let mut value: Self =
            serde_json::from_slice(&bytes).map_err(|_| invalid("Malformed review receipt."))?;
        value.validate()?;
        let expected = std::mem::take(&mut value.fingerprint);
        if digest(&(&value, body))? != expected {
            return Err(invalid("Review receipt or body fingerprint mismatch."));
        }
        value.fingerprint = expected;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservation_keeps_the_first_baseline_and_refuses_corruption_or_changed_intent() {
        let env = crate::test_support::TestEnv::new();
        let dir = tempfile::tempdir().unwrap();
        env.set("GB_CONFIG_DIR", dir.path());
        let key = digest(&"intent").unwrap();
        let (_, fresh) = reserve(&key, "fingerprint".into(), vec![1, 2]).unwrap();
        assert!(fresh);
        let (receipt, fresh) = reserve(&key, "fingerprint".into(), vec![1, 2, 3]).unwrap();
        assert!(!fresh);
        assert_eq!(receipt.before_ids, vec![1, 2]);
        assert!(reserve(&key, "changed".into(), Vec::new()).is_err());
        std::fs::write(
            dir.path().join("review-writes").join(format!("{key}.json")),
            "incomplete",
        )
        .unwrap();
        assert!(reserve(&key, "fingerprint".into(), Vec::new()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn reservation_refuses_symlink_directories() {
        let env = crate::test_support::TestEnv::new();
        let dir = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        env.set("GB_CONFIG_DIR", dir.path());
        std::os::unix::fs::symlink(target.path(), dir.path().join("review-writes")).unwrap();
        assert!(reserve(
            &digest(&"intent").unwrap(),
            "fingerprint".into(),
            Vec::new()
        )
        .is_err());
        assert_eq!(std::fs::read_dir(target.path()).unwrap().count(), 0);
    }

    #[test]
    fn handoff_rejects_invalid_and_linked_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("handoff");
        let body = "text";
        let load = || Handoff::load(&path, body);
        assert!(load().is_err());
        Handoff {
            version: 1,
            instance_hash: digest(&"instance").unwrap(),
            repository: "alice/project".into(),
            number: 1,
            actor: "alice".into(),
            action: "reply".into(),
            base: "a".repeat(40),
            head: "b".repeat(40),
            path: "file".into(),
            old_line: None,
            new_line: Some(1),
            reply_to: Some(1),
            before_ids: vec![1],
            fingerprint: String::new(),
        }
        .save(&path, body)
        .unwrap();
        assert!(load().is_ok());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(Handoff::load(&link, body).is_err());
            assert!(load().unwrap().save(&link, body).is_err());
            let hard = dir.path().join("hard");
            fs::hard_link(&path, &hard).unwrap();
            assert!(load().is_err());
            fs::remove_file(hard).unwrap();
        }
        let mut handoff = load().unwrap();
        handoff.before_ids.push(2);
        fs::write(&path, serde_json::to_vec(&handoff).unwrap()).unwrap();
        assert!(load().is_err());
        handoff.version = 2;
        assert!(handoff.validate().is_err());
        fs::write(&path, "{").unwrap();
        assert!(load().is_err());
        fs::write(&path, vec![0; MAX_BYTES as usize + 1]).unwrap();
        assert!(load().is_err());
    }
}
