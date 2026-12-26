//! Changing an archive in place: delete, rename, comment, lock, protect,
//! convert.

use crate::create::{self, Created, Member, Options};
use crate::ctx::{self, Ctx};
use crate::error::{Error, Result};
use crate::formats;
use crate::i18n::tr;
use crate::model::{Format, Listing};
use crate::recovery;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Options that write an archive again as it was.
fn same(listing: &Listing, password: Option<&str>) -> Options {
    let mut options = Options {
        format: listing.info.format.ext(),
        password: password.map(str::to_string),
        solid: listing.info.solid,
        ..Options::default()
    };
    // RAR members name their method as `m3:32m`.
    let level = listing.entries.iter().filter(|e| !e.is_dir && e.size > 0);
    options.level = level
        .filter_map(|e| e.method.strip_prefix('m')?.chars().next()?.to_digit(10))
        .max()
        .unwrap_or(3)
        .min(5) as u8;
    if listing.info.format != Format::Rar || !listing.info.encrypted {
        // Old members keep their own encryption, or have none.
        if !listing.info.names_encrypted {
            options.password = None;
        }
    }
    create::inherit(&mut options, listing);
    options
}

fn open(archive: &Path, password: &mut Option<String>, ctx: &Ctx) -> Result<Listing> {
    let listing = formats::list_asking(archive, password, ctx)?;
    create::check_changeable(archive, &listing)?;
    if listing.info.encrypted && password.is_none() && listing.info.format != Format::Zip {
        // The members have to be read to be written again.
        *password = Some(
            ctx.ui
                .password(&ctx::display(archive), false)
                .ok_or(Error::Password(false))?,
        );
    }
    Ok(listing)
}

fn rewrite(
    archive: &Path,
    listing: Listing,
    password: Option<String>,
    members: Vec<Member>,
    options: &Options,
    ctx: &Arc<Ctx>,
) -> Result<()> {
    let mut password = password;
    let mut options = options.clone();
    let format = listing.info.format;
    loop {
        let old = Some((listing.clone(), password.clone()));
        match create::write(archive, format, members.clone(), old, &options, ctx) {
            Err(Error::Password(wrong)) => {
                let given = ctx.ui.password(&ctx::display(archive), wrong);
                password = Some(given.ok_or(Error::Password(wrong))?);
                if options.password.is_some() {
                    options.password.clone_from(&password);
                }
            }
            other => return other.map(|_| ()),
        }
    }
}

/// Deletes members; folders take everything in them along.
pub fn delete(
    archive: &Path,
    indices: &HashSet<usize>,
    mut password: Option<String>,
    ctx: &Arc<Ctx>,
) -> Result<usize> {
    let listing = open(archive, &mut password, ctx)?;
    let folders: Vec<String> = listing
        .entries
        .iter()
        .filter(|e| e.is_dir && indices.contains(&e.index))
        .map(|e| format!("{}/", e.name))
        .collect();
    let members: Vec<Member> = listing
        .entries
        .iter()
        .filter(|e| !indices.contains(&e.index) && !folders.iter().any(|f| e.name.starts_with(f)))
        .map(Member::from_entry)
        .collect();
    let removed = listing.entries.len() - members.len();
    if removed == 0 {
        return Ok(0);
    }
    if members.is_empty() {
        // Like WinRAR: an archive with nothing in it goes away.
        std::fs::remove_file(archive)?;
        let _ = std::fs::remove_file(recovery::sidecar_name(archive));
        return Ok(removed);
    }
    let options = same(&listing, password.as_deref());
    rewrite(archive, listing, password, members, &options, ctx)?;
    Ok(removed)
}

/// Renames members, given pairs of old and new full names.
pub fn rename(
    archive: &Path,
    pairs: &[(String, String)],
    mut password: Option<String>,
    ctx: &Arc<Ctx>,
) -> Result<usize> {
    let listing = open(archive, &mut password, ctx)?;
    let mut changed = 0;
    let mut members = Vec::new();
    for entry in &listing.entries {
        let mut member = Member::from_entry(entry);
        for (from, to) in pairs {
            let to = to.trim_matches('/');
            if to.is_empty() {
                return Err(Error::msg(tr("Nama baru kosong", "The new name is empty")));
            }
            if member.name == *from {
                member.name = to.to_string();
                changed += 1;
                break;
            }
            // Folders need not have an entry of their own.
            let below = member.name.strip_prefix(from.as_str());
            if let Some(rest) = below.and_then(|r| r.strip_prefix('/')) {
                member.name = format!("{to}/{rest}");
                changed += 1;
                break;
            }
        }
        members.push(member);
    }
    if changed == 0 {
        return Ok(0);
    }
    let mut names = HashMap::new();
    for m in &members {
        if let Some(is_dir) = names.insert(m.name.as_str(), m.is_dir) {
            if !(is_dir && m.is_dir) {
                return Err(Error::msg(format!(
                    "{}: {}",
                    m.name,
                    tr(
                        "nama ini sudah ada di arsip",
                        "this name exists in the archive"
                    )
                )));
            }
        }
    }
    let options = same(&listing, password.as_deref());
    rewrite(archive, listing, password, members, &options, ctx)?;
    Ok(changed)
}

fn change(
    archive: &Path,
    mut password: Option<String>,
    ctx: &Arc<Ctx>,
    edit: impl FnOnce(&Listing, &mut Options) -> Result<()>,
) -> Result<()> {
    let listing = open(archive, &mut password, ctx)?;
    let mut options = same(&listing, password.as_deref());
    edit(&listing, &mut options)?;
    let members = listing.entries.iter().map(Member::from_entry).collect();
    rewrite(archive, listing, password, members, &options, ctx)
}

pub fn set_comment(
    archive: &Path,
    comment: &str,
    password: Option<String>,
    ctx: &Arc<Ctx>,
) -> Result<()> {
    change(archive, password, ctx, |listing, options| {
        if !listing.info.format.has_comment() {
            return Err(Error::msg(tr(
                "Hanya RAR dan ZIP yang memiliki komentar",
                "Only RAR and ZIP archives have comments",
            )));
        }
        options.comment = Some(comment.to_string());
        Ok(())
    })
}

pub fn lock(archive: &Path, password: Option<String>, ctx: &Arc<Ctx>) -> Result<()> {
    change(archive, password, ctx, |listing, options| {
        if listing.info.format != Format::Rar {
            return Err(Error::msg(tr(
                "Hanya arsip RAR yang bisa dikunci",
                "Only RAR archives can be locked",
            )));
        }
        options.lock = true;
        Ok(())
    })
}

/// Adds recovery data: inside a RAR archive, in a file beside any other.
pub fn protect(
    archive: &Path,
    percent: u32,
    mut password: Option<String>,
    ctx: &Arc<Ctx>,
) -> Result<()> {
    let format = formats::detect(archive)?.format;
    if format != Format::Rar {
        recovery::create_sidecar(archive, percent, ctx)?;
        return Ok(());
    }
    let listing = open(archive, &mut password, ctx)?;
    let mut options = same(&listing, password.as_deref());
    options.recovery_percent = percent.clamp(1, 100);
    let members = listing.entries.iter().map(Member::from_entry).collect();
    rewrite(archive, listing, password, members, &options, ctx)
}

/// Writes the members of `archive` into a new archive of another format.
pub fn convert(
    archive: &Path,
    target: &Path,
    options: &Options,
    mut password: Option<String>,
    ctx: &Arc<Ctx>,
) -> Result<Created> {
    let listing = formats::list_asking(archive, &mut password, ctx)?;
    let mut options = options.clone();
    if options.comment.is_none() {
        options.comment.clone_from(&listing.info.comment);
    }
    let folder = target.parent().filter(|p| !p.as_os_str().is_empty());
    let staging = crate::util::TempDir::new(folder)?;
    let mut extract = crate::extract::Options::new(staging.path());
    extract.password.clone_from(&password);
    extract.overwrite = crate::extract::Overwrite::All;
    extract.mark_of_web = false;
    extract.set_created = true;
    extract.known = Some(listing.clone());
    let done = crate::extract::extract(archive, &extract, ctx)?;
    if done.failed > 0 {
        return Err(Error::corrupt(tr(
            "sebagian file tidak bisa dibaca",
            "some files could not be read",
        )));
    }
    // Everything at the top of the folder, stored below its own name.
    let mut inputs: Vec<create::Input> = std::fs::read_dir(staging.path())?
        .flatten()
        .map(|e| create::Input::below(e.path(), staging.path()))
        .collect();
    inputs.sort_by(|a, b| a.path.cmp(&b.path));
    options.fresh = true;
    options.delete_after = None;
    options.prefix.clear();
    create::create(target, &inputs, &options, ctx)
}

/// The name a converted archive gets beside the old one.
pub fn converted_name(archive: &Path, format: Format, folder: Option<&Path>) -> PathBuf {
    let name = format!("{}.{}", crate::extract::stem(archive), format.ext());
    match folder {
        Some(folder) => folder.join(name),
        None => archive.with_file_name(name),
    }
}
