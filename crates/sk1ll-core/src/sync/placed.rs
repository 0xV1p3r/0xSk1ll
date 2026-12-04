//! What sync placed where: the Item ID and provenance of each skill and
//! rule file it placed, and what it last wrote to a block instructions
//! file it created. Kept in the recovery area's state directory
//! (`.placements`, see [`crate::recovery::root`]), where they always were:
//! recovery tags each entry it sets aside with the record of what was
//! placed there, so Adopt finds the item it came from.

use super::*;
use crate::recovery::{Kind, Provenance, RepoIdentity};

#[derive(Serialize, Deserialize)]
pub(crate) struct PlacementId {
    pub(crate) id: Option<ItemId>,
    pub(crate) provenance: Provenance,
}

fn placement_path(kind: Kind, dest: &Path) -> Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let absolute = std::path::absolute(dest).at(dest)?;
    let digest = Sha256::digest(crate::git::path_bytes(&absolute));
    Ok(crate::recovery::root()?.join(".placements").join(format!("{kind:?}-{}", crate::hash::hex(&digest))))
}

/// Where the record a change in progress gives `dest` waits (see
/// [`prepare_placement`]).
fn pending_placement_path(kind: Kind, dest: &Path) -> Result<PathBuf> {
    let mut path = placement_path(kind, dest)?.into_os_string();
    path.push(".pending");
    Ok(path.into())
}

fn placement_record(repo: &Repo, source: Option<&Path>, id: Option<&ItemId>) -> Result<Option<PlacementId>> {
    source
        .map(|source| Ok(PlacementId { id: id.cloned(), provenance: Provenance::current(repo, Some(source))? }))
        .transpose()
}

fn write_record<T: Serialize>(path: &Path, record: &T) -> Result<()> {
    crate::recovery::make_private_dirs(path.parent().unwrap())?;
    let bytes = serde_json::to_vec(record).map_err(|e| Error::Invalid(e.to_string()))?;
    crate::config_file::replace_private(path, &bytes)
}

/// Records the Item ID and provenance of what sync placed at `dest`
/// from `source` (`None`: nothing of the repo's is there any more).
pub(super) fn record_placement(
    repo: &Repo,
    kind: Kind,
    dest: &Path,
    source: Option<&Path>,
    id: Option<&ItemId>,
) -> Result<()> {
    let path = placement_path(kind, dest)?;
    match placement_record(repo, source, id)? {
        Some(record) => write_record(&path, &Some(record))?,
        None => remove_if_there(&path)?,
    }
    remove_if_there(&pending_placement_path(kind, dest)?)
}

/// The write-ahead half of [`record_placement`], for a change the
/// ownership index records as an intent: the record takes effect when
/// [`settle_placement`] finds the change made, by the same operation or
/// by the recovery that settles its intent.
pub(super) fn prepare_placement(
    repo: &Repo,
    kind: Kind,
    dest: &Path,
    source: Option<&Path>,
    id: Option<&ItemId>,
) -> Result<()> {
    write_record(&pending_placement_path(kind, dest)?, &placement_record(repo, source, id)?)
}

/// Settles the record [`prepare_placement`] left for `dest`: it takes
/// effect if the change was `made`, and is dropped otherwise.
pub(super) fn settle_placement(kind: Kind, dest: &Path, made: bool) -> Result<()> {
    let pending = pending_placement_path(kind, dest)?;
    let Some(record) = read_placement::<Option<PlacementId>>(&pending)? else { return Ok(()) };
    if made {
        let path = placement_path(kind, dest)?;
        match record {
            Some(_) => fs::rename(&pending, &path).at(&path)?,
            None => remove_if_there(&path)?,
        }
    }
    remove_if_there(&pending)
}

/// What sync last wrote to a block instructions file it created: the
/// hash of the whole text, and the file it published: its identity and
/// payload fingerprint (bytes and mode).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CreatedBlock {
    pub(crate) written: String,
    pub(crate) file: FileId,
    pub(crate) payload: String,
}

impl CreatedBlock {
    /// Whether `path` is still the very file sync published (its
    /// identity), whatever it holds now.
    pub(super) fn same_file(&self, path: &Path) -> Result<bool> {
        Ok(rule_identity(path)? == Some(self.file))
    }

    /// Whether `path` is still the very file sync published, unchanged.
    pub(super) fn is(&self, path: &Path) -> Result<bool> {
        Ok(rule_identity(path)? == Some(self.file)
            && crate::recovery::fingerprint(Kind::Instructions, path)?.as_deref() == Some(self.written.as_str())
            && hash_payload(path)? == self.payload)
    }
}

/// What sync last wrote to the block instructions file at `dest`, if
/// sync created it (see [`record_created_block`]).
pub(super) fn created_block(dest: &Path) -> Result<Option<CreatedBlock>> {
    read_placement::<CreatedBlock>(&placement_path(Kind::Instructions, dest)?)
}

/// Records that sync created the block instructions file at `dest`
/// and last published `created` there; `None` forgets it, for good.
pub(super) fn record_created_block(dest: &Path, created: Option<&CreatedBlock>) -> Result<()> {
    let path = placement_path(Kind::Instructions, dest)?;
    match created {
        Some(created) => write_record(&path, created),
        None => remove_if_there(&path),
    }
}

fn read_placement<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    crate::config_file::read_text(path, false)?
        .map(|text| {
            serde_json::from_str::<T>(&text)
                .map_err(|error| Error::Parse { path: path.to_path_buf(), message: error.to_string() })
        })
        .transpose()
}

/// The record of what sync placed at `dest` (a skill or rule file).
pub(crate) fn placement(kind: Kind, dest: &Path) -> Result<Option<PlacementId>> {
    if matches!(kind, Kind::Instructions | Kind::Draft) {
        return Ok(None);
    }
    read_placement(&placement_path(kind, dest)?)
}

/// Whether the placement at `dest` lacks the record of coming from
/// `source` with the Item ID `id`. `pending`: the ownership index has a
/// change in progress there that recovery will settle as made, so its
/// prepared record is the one that counts.
pub(super) fn placement_needs_id(
    repo: &Repo,
    kind: Kind,
    dest: &Path,
    source: &Path,
    id: Option<&ItemId>,
    pending: bool,
) -> Result<bool> {
    let prepared = match pending {
        true => read_placement::<Option<PlacementId>>(&pending_placement_path(kind, dest)?)?,
        false => None,
    };
    let placed = match prepared {
        Some(record) => record,
        None => placement(kind, dest)?,
    };
    let root = RepoIdentity::of(repo)?;
    let source = source.strip_prefix(repo.root()).unwrap_or(source);
    Ok(placed.is_none_or(|record| {
        record.id.as_ref() != id
            || record.provenance.repo != root
            || record.provenance.source.as_deref() != Some(source)
    }))
}

/// The Item ID sync recorded for what it placed at `dest`: `None` if it
/// recorded nothing there (placed before Item IDs, say), `Some(None)` if
/// the item had no Item ID then.
pub(super) fn placed_id(kind: Kind, dest: &Path) -> Result<Option<Option<ItemId>>> {
    Ok(placement(kind, dest)?.map(|record| record.id))
}

/// Where the skill sync placed at `dest` came from (personal or imported),
/// if it recorded that.
pub fn skill_placement_origin(dest: &Path) -> Result<Option<Origin>> {
    Ok(placement(Kind::Skill, dest)?.and_then(|record| record.provenance.origin()))
}

pub(crate) fn remove_if_there(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).at(path),
        _ => Ok(()),
    }
}
