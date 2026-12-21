//! "Who is using this file?", answered by the Restart Manager.
//!
//! The Restart Manager session is the unit of work: files are registered with
//! `RmRegisterResources`, then `RmGetList` reports the applications and services
//! that use them. That needs no administrator rights for processes this user may
//! query; processes of other users, and elevated ones seen from an unelevated
//! caller, simply do not appear.
//!
//! A dropped folder is walked file by file. The walk is bounded in time as well
//! as in count, and links are never followed: junctions loop, and a link into a
//! directory spells the same files twice. The lookup itself runs on a blocking
//! thread (see `crate::blocking`), because the walk can take as long as the disk
//! wants.
//!
//! Written from the Restart Manager documentation (RmStartSession,
//! RmRegisterResources, RmGetList, RmEndSession, RM_PROCESS_INFO) for HyperTask's
//! own caller: a folder drop must still answer for the files it could check when
//! some of them a session cannot inspect at all.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_MORE_DATA, FILETIME};
use windows::Win32::System::RestartManager::{
    RM_APP_TYPE, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources, RmStartSession,
};
use windows::core::{PCWSTR, PWSTR};

/// Files collected from a dropped folder at most. A drive root would otherwise
/// be walked for as long as the disk answers.
const FOLDER_FILE_LIMIT: usize = 12_000;
/// How long collecting and querying a dropped folder may take, in all.
const LOOKUP_BUDGET: Duration = Duration::from_secs(15);
/// Files registered with the Restart Manager per call.
const REGISTRATION_GROUP: usize = 400;
/// Growing the `RmGetList` buffer: the list can grow between the sizing call and
/// the reading one, so give the second call a little headroom and retry.
const LIST_SLACK: u32 = 8;
/// How many times the list is read before giving up on it.
const LIST_ATTEMPTS: usize = 4;

/// One process holding at least one of the checked files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub pid: u32,
    /// Creation time as a FILETIME (100 ns ticks since 1601), as everywhere else a `ProcKey` is checked.
    pub started: u64,
    /// The program's own name for itself, or the service's, when the Manager knows one.
    pub display: String,
    /// The service short name, when the holder runs as a service.
    pub service_short: Option<String>,
    /// A critical system process. `terminate` refuses these, and the dialog
    /// leaves them unselected: ending one would stop Windows.
    pub critical: bool,
}

/// What a lookup found.
#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub holders: Vec<Holder>,
    /// Files the Manager was actually asked about.
    pub asked: usize,
    /// Files that were collected but never asked about: the walk stopped early,
    /// or the Manager refused the file outright.
    pub skipped: usize,
    /// The walk or the querying ran out of its budget (or its file limit) with
    /// files still unvisited.
    pub cut_short: bool,
}

fn wide_of(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

fn text_of(units: &[u16]) -> String {
    let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

fn ticks_of(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

/// Ends the Restart Manager session when the scope drops. The session handle is
/// released however the query inside went.
struct Session(u32);

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = RmEndSession(self.0);
        }
    }
}

/// One directory entry from a folder walk: a file to query, or a folder to open.
enum WalkItem {
    Folder(PathBuf),
    File(PathBuf),
}

/// Reads one directory, in the order the filesystem hands entries back, keeping
/// files and folders apart. Entries that cannot be classified are dropped.
fn read_folder(folder: &Path) -> Vec<WalkItem> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        // A symlink is neither followed nor queried: junction cycles would
        // loop the walk, and a link spells its target's files twice.
        if kind.is_symlink() {
            continue;
        }
        let path = entry.path();
        if kind.is_dir() {
            items.push(WalkItem::Folder(path));
        } else {
            items.push(WalkItem::File(path));
        }
    }
    items
}

/// Every file under `roots`, in walk order, without following links: a folder
/// contributes the files beneath it, a file contributes itself, and a link
/// reached as a root still names its target's files when the root itself is a
/// folder. Stops at `limit` files or when `deadline` passes; either stop sets
/// `cut_short`.
fn gather_files(roots: &[PathBuf], limit: usize, deadline: Instant) -> (Vec<PathBuf>, bool) {
    let mut gathered: Vec<PathBuf> = Vec::new();
    let mut cut_short = false;
    // A stack of pending items, newest on top; roots are seeded in reverse so
    // the first root is visited first.
    let mut pending: Vec<WalkItem> = Vec::new();
    for root in roots.iter().rev() {
        if root.is_dir() {
            pending.push(WalkItem::Folder(root.clone()));
        } else if root.is_file() {
            pending.push(WalkItem::File(root.clone()));
        }
    }
    while let Some(item) = pending.pop() {
        match item {
            WalkItem::Folder(folder) => {
                if Instant::now() >= deadline {
                    cut_short = true;
                    break;
                }
                // Reversed so the walk stays in directory order off the stack.
                let mut contents = read_folder(&folder);
                contents.reverse();
                pending.extend(contents);
            }
            WalkItem::File(file) => {
                if gathered.len() >= limit {
                    cut_short = true;
                    break;
                }
                gathered.push(file);
            }
        }
    }
    (gathered, cut_short)
}

/// The processes using any of `paths`, plus how many files were not reached.
/// `Err` is reserved for not being able to start a session at all; a file the
/// Manager refuses costs only that file (see `Answer::skipped`).
pub fn holders_of(paths: &[PathBuf]) -> Result<Answer, String> {
    let deadline = Instant::now() + LOOKUP_BUDGET;
    let (files, cut_short) = gather_files(paths, FOLDER_FILE_LIMIT, deadline);
    let mut answer = Answer {
        cut_short,
        ..Default::default()
    };
    if files.is_empty() {
        return Ok(answer);
    }

    answer.skipped = files.len();
    let (rows, asked) = question(&files, deadline);
    answer.asked = asked;
    answer.skipped -= asked.min(answer.skipped);
    if Instant::now() >= deadline {
        answer.cut_short = true;
    }
    answer.holders = rows.into_iter().map(holder_of).collect();
    answer.holders.sort_by_key(|h| (h.pid, h.started));
    answer.holders.dedup_by_key(|h| (h.pid, h.started));
    Ok(answer)
}

fn holder_of(row: RM_PROCESS_INFO) -> Holder {
    let service = text_of(&row.strServiceShortName);
    let mut display = text_of(&row.strAppName);
    if display.is_empty() {
        display = service.clone();
    }
    Holder {
        pid: row.Process.dwProcessId,
        started: ticks_of(row.Process.ProcessStartTime),
        display,
        service_short: (!service.is_empty()).then_some(service),
        critical: row.ApplicationType == RM_APP_TYPE(1000),
    }
}

/// Asks the Manager about `files`, in groups of `REGISTRATION_GROUP`, and
/// returns every process it reports plus how many files it was actually asked
/// about. Each group is asked in its own session: `RmRegisterResources` adds
/// to the session's list and `RmGetList` reports on everything registered so
/// far, so one shared session would make every later group fail once a bad
/// file is in it, and would re-report earlier holders at every step. A group
/// the Manager rejects is halved and retried; each attempt gets a fresh
/// session, so the halves start clean. A single file that still fails counts
/// as not asked about. The deadline bounds the retrying: files unasked by
/// then are left out entirely.
fn question(files: &[PathBuf], deadline: Instant) -> (Vec<RM_PROCESS_INFO>, usize) {
    question_with_ask(files, deadline, ask_group)
}

/// `question` with the asking step given, so the halving and the skipped count
/// can be tested without a file the Manager refuses. `ask` registers one group
/// in its own session and reads it back, or refuses it.
fn question_with_ask<F>(files: &[PathBuf], deadline: Instant, mut ask: F) -> (Vec<RM_PROCESS_INFO>, usize)
where
    F: FnMut(&[PathBuf]) -> Result<Vec<RM_PROCESS_INFO>, ()>,
{
    let mut rows: Vec<RM_PROCESS_INFO> = Vec::new();
    let mut asked = 0usize;
    let mut groups: Vec<&[PathBuf]> = files.chunks(REGISTRATION_GROUP).collect();
    while let Some(group) = groups.pop() {
        if Instant::now() >= deadline {
            break;
        }
        match ask(group) {
            Ok(found) => {
                asked += group.len();
                rows.extend(found);
            }
            Err(()) if group.len() == 1 => {
                // Not asked about: `asked` is not credited, so the caller
                // counts this file among the skipped.
            }
            Err(()) => {
                let (first, rest) = group.split_at(group.len() / 2);
                groups.push(rest);
                groups.push(first);
            }
        }
    }
    (rows, asked)
}

/// One group in its own session: register, read, end. `Err(())` means the
/// Manager refused the group; the caller decides whether to halve it.
fn ask_group(group: &[PathBuf]) -> Result<Vec<RM_PROCESS_INFO>, ()> {
    let mut handle = 0u32;
    let mut key = [0u16; 33];
    let started = unsafe { RmStartSession(&mut handle, None, PWSTR(key.as_mut_ptr())) };
    if started.is_err() {
        return Err(());
    }
    let session = Session(handle);
    let wides: Vec<Vec<u16>> = group.iter().map(|p| wide_of(p)).collect();
    let pointers: Vec<PCWSTR> = wides.iter().map(|w| PCWSTR(w.as_ptr())).collect();
    let registered = unsafe { RmRegisterResources(session.0, Some(&pointers), None, None) };
    if registered.is_err() {
        return Err(());
    }
    read_list(&session)
}

/// Reads the registered list under `RmGetList`. The count is learned with a
/// null buffer first; the buffer is then sized from that count, with headroom,
/// because the list can grow between the two calls. `ERROR_MORE_DATA` on the
/// reading call therefore retries the sizing instead of failing.
fn read_list(session: &Session) -> Result<Vec<RM_PROCESS_INFO>, ()> {
    for _ in 0..LIST_ATTEMPTS {
        let (mut needed, mut count, mut reasons) = (0u32, 0u32, 0u32);
        let sized = unsafe { RmGetList(session.0, &mut needed, &mut count, None, &mut reasons) };
        if sized.is_ok() {
            return Ok(Vec::new());
        }
        if sized != ERROR_MORE_DATA {
            return Err(());
        }
        count = needed.saturating_add(LIST_SLACK);
        let mut buffer = vec![RM_PROCESS_INFO::default(); count as usize];
        let read =
            unsafe { RmGetList(session.0, &mut needed, &mut count, Some(buffer.as_mut_ptr()), &mut reasons) };
        if read.is_ok() {
            buffer.truncate(count as usize);
            return Ok(buffer);
        }
        if read != ERROR_MORE_DATA {
            return Err(());
        }
    }
    Err(())
}

/// The file names of `files`, for tests of `gather_files` ordering.
#[cfg(test)]
fn names_of(files: &[PathBuf]) -> Vec<String> {
    files
        .iter()
        .map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_of_ends_with_a_null_and_keeps_the_path() {
        let w = wide_of(Path::new(r"C:\dir\file.txt"));
        assert_eq!(*w.last().unwrap(), 0);
        assert_eq!(String::from_utf16_lossy(&w[..w.len() - 1]), r"C:\dir\file.txt");
    }

    #[test]
    fn text_of_ends_at_the_first_null() {
        assert_eq!(text_of(&[b'a' as u16, b'b' as u16, 0, b'z' as u16]), "ab");
        assert_eq!(text_of(&[]), "");
    }

    fn temp_file(name: &str, content: &[u8]) -> PathBuf {
        let path = std::env::temp_dir().join(format!("hypertask-filelock-{name}-{}", std::process::id()));
        std::fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn an_open_file_reports_this_process_and_a_closed_one_reports_nobody() {
        let held_path = temp_file("held.txt", b"held");
        let _held = std::fs::File::open(&held_path).unwrap();
        let answer = holders_of(std::slice::from_ref(&held_path)).unwrap();
        assert_eq!(answer.asked, 1);
        assert_eq!(answer.skipped, 0);
        assert!(
            answer.holders.iter().any(|h| h.pid == std::process::id()),
            "holders: {:?}",
            answer.holders
        );

        let free_path = temp_file("free.txt", b"free");
        let answer = holders_of(std::slice::from_ref(&free_path)).unwrap();
        assert!(answer.holders.is_empty(), "holders: {:?}", answer.holders);
        assert_eq!(answer.asked, 1);
        let _ = std::fs::remove_file(&held_path);
        let _ = std::fs::remove_file(&free_path);
    }

    #[test]
    fn one_bad_file_does_not_hide_the_rest() {
        // A held file and an unheld one in a single drop: both are asked about,
        // and the held one's process is still reported.
        let held_path = temp_file("held2.txt", b"held");
        let _held = std::fs::File::open(&held_path).unwrap();
        let free_path = temp_file("free2.txt", b"free");
        let answer = holders_of(&[held_path.clone(), free_path.clone()]).unwrap();
        assert_eq!(answer.asked, 2, "answer: {answer:?}");
        assert!(
            answer.holders.iter().any(|h| h.pid == std::process::id()),
            "holders: {:?}",
            answer.holders
        );
        let _ = std::fs::remove_file(&held_path);
        let _ = std::fs::remove_file(&free_path);
    }

    #[test]
    fn a_refused_group_is_halved_and_the_bad_file_counts_as_skipped() {
        // The live tests above never make the Manager refuse a group, so the
        // halving never runs there. Inject the refusal: one path is "bad" and
        // any group containing it is refused, as a registration fails whole.
        let bad = PathBuf::from("bad.bin");
        let good = |n: &str| PathBuf::from(n);
        let files = vec![good("a.bin"), good("b.bin"), bad.clone(), good("c.bin"), good("d.bin")];
        let deadline = Instant::now() + Duration::from_secs(60);
        let (rows, asked) = question_with_ask(&files, deadline, |group| {
            if group.iter().any(|p| p == &bad) {
                Err(())
            } else {
                Ok(group
                    .iter()
                    .map(|p| RM_PROCESS_INFO {
                        Process: windows::Win32::System::RestartManager::RM_UNIQUE_PROCESS {
                            dwProcessId: p.file_name().unwrap().to_string_lossy().len() as u32,
                            ..Default::default()
                        },
                        ..Default::default()
                    })
                    .collect())
            }
        });
        assert_eq!(rows.len(), 4, "every good file was asked about once: {rows:?}");
        assert_eq!(asked, 4, "the bad file alone is not credited as asked");
        assert_eq!(files.len() - asked, 1, "and alone counts as skipped");
    }

    fn temp_folder(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hypertask-filelock-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn gathering_stops_at_the_limit_and_says_so() {
        let dir = temp_folder("dir");
        for i in 0..5 {
            std::fs::write(dir.join(format!("f{i}.txt")), b"x").unwrap();
        }
        let far = Instant::now() + Duration::from_secs(60);
        let (files, cut) = gather_files(std::slice::from_ref(&dir), 3, far);
        assert_eq!(files.len(), 3);
        assert!(cut);
        let (files, cut) = gather_files(std::slice::from_ref(&dir), 10, far);
        assert_eq!(files.len(), 5);
        assert!(!cut);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_past_deadline_gathers_nothing_and_says_so() {
        let dir = temp_folder("past");
        std::fs::write(dir.join("only.txt"), b"x").unwrap();
        let (files, cut) = gather_files(std::slice::from_ref(&dir), 10, Instant::now() - Duration::from_secs(1));
        assert!(files.is_empty(), "files: {:?}", names_of(&files));
        assert!(cut);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_link_inside_a_folder_is_not_followed() {
        let dir = temp_folder("links");
        let inner = dir.join("real");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(dir.join("a.txt"), b"a").unwrap();
        std::fs::write(inner.join("b.txt"), b"b").unwrap();
        // A junction from the folder to its own subfolder, and a file link
        // standing in for a.txt. Neither may be walked or queried.
        let junction = dir.join("loop");
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J", junction.to_str().unwrap(), inner.to_str().unwrap()])
            .output();
        let linked = std::process::Command::new("cmd")
            .args(["/c", "mklink", dir.join("alias.txt").to_str().unwrap(), dir.join("a.txt").to_str().unwrap()])
            .output();
        let _ = (made, linked);
        let far = Instant::now() + Duration::from_secs(60);
        let (files, cut) = gather_files(std::slice::from_ref(&dir), 10, far);
        let names = names_of(&files);
        assert_eq!(files.len(), 2, "files: {names:?}");
        assert!(names.contains(&"a.txt".to_string()), "files: {names:?}");
        assert!(names.contains(&"b.txt".to_string()), "files: {names:?}");
        assert!(!cut);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn critical_meaning_is_the_documented_one() {
        // RM_APP_TYPE: 1000 is RmCritical (see the RM_PROCESS_INFO docs). The
        // dialog leaves such holders unselected, and terminate() refuses them
        // outright, so the mapping is pinned here rather than assumed.
        let plain = RM_PROCESS_INFO {
            ApplicationType: RM_APP_TYPE(999),
            ..Default::default()
        };
        assert!(!holder_of(plain).critical);
        let critical = RM_PROCESS_INFO {
            ApplicationType: RM_APP_TYPE(1000),
            ..Default::default()
        };
        assert!(holder_of(critical).critical);
    }
}
