//! Where content came from: the repo (by identity, not only by path), its
//! `HEAD` then, and the repo item's path. Recovery entries and sync's
//! placement records both store it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::skill::Origin;
use crate::{IoExt, Repo, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RepoIdentity {
    #[serde(with = "stored_path")]
    pub(crate) root: PathBuf,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
}

impl RepoIdentity {
    pub(crate) fn of(repo: &Repo) -> Result<Self> {
        let root = repo.root().to_path_buf();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = root.metadata().at(&root)?;
            Ok(Self { root, device: meta.dev(), inode: meta.ino() })
        }
        #[cfg(not(unix))]
        Ok(Self { root })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Provenance {
    pub(crate) repo: RepoIdentity,
    pub(crate) head: Option<String>,
    #[serde(default, with = "stored_path::optional")]
    pub(crate) source: Option<PathBuf>,
}

impl Provenance {
    pub(crate) fn current(repo: &Repo, source: Option<&Path>) -> Result<Self> {
        let repo_git = crate::git::RepoGit::with_env(repo.root(), &[("GIT_OPTIONAL_LOCKS".into(), "0".into())])?;
        let git = || repo_git.git();
        let head = if git().args(["rev-parse", "--verify", "--quiet", "HEAD"]).succeeds()? {
            Some(git().args(["rev-parse", "HEAD"]).text()?)
        } else {
            None
        };
        Ok(Self {
            repo: RepoIdentity::of(repo)?,
            head,
            source: source.map(|path| path.strip_prefix(repo.root()).unwrap_or(path).into()),
        })
    }

    pub(crate) fn origin(&self) -> Option<Origin> {
        self.source.as_ref().and_then(|path| {
            if path.starts_with(crate::skill::IMPORTED_DIR) {
                Some(Origin::Imported)
            } else if path.starts_with(crate::skill::PERSONAL_DIR) {
                Some(Origin::Personal)
            } else {
                None
            }
        })
    }
}

/// A path as stored: as text where it is UTF-8, else git-quoted.
pub(crate) mod stored_path {
    use std::path::{Path, PathBuf};

    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Stored<'a> {
        Text(std::borrow::Cow<'a, str>),
        Bytes { git_quoted: std::borrow::Cow<'a, str> },
    }

    pub(crate) fn serialize<S: serde::Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
        match path.to_str() {
            Some(text) => Stored::Text(text.into()),
            None => Stored::Bytes { git_quoted: crate::draft::quote_path(&crate::git::path_bytes(path)).into() },
        }
        .serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<PathBuf, D::Error> {
        match Stored::deserialize(deserializer)? {
            Stored::Text(text) => Ok(PathBuf::from(text.as_ref())),
            Stored::Bytes { git_quoted } => crate::draft::unquote_path(&git_quoted)
                .map(|raw| crate::git::path_from_bytes(&raw))
                .ok_or_else(|| serde::de::Error::custom("invalid quoted path")),
        }
    }

    pub(crate) mod optional {
        use std::path::PathBuf;

        use serde::{Deserialize, Serialize};

        #[derive(Serialize, Deserialize)]
        struct Stored(#[serde(with = "super")] PathBuf);

        pub(crate) fn serialize<S: serde::Serializer>(
            path: &Option<PathBuf>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            path.clone().map(Stored).serialize(serializer)
        }

        pub(crate) fn deserialize<'de, D: serde::Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<PathBuf>, D::Error> {
            Ok(Option::<Stored>::deserialize(deserializer)?.map(|Stored(path)| path))
        }
    }
}
