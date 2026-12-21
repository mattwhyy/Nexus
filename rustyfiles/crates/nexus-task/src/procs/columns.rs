//! Which columns the process table shows, and in what order. The first seven are the ones Windows' Task Manager has;
//! the rest are optional and come from the picker (the Columns button). The set is kept between runs, by the columns'
//! saved names, so a name that is later reworded or translated still finds its column.

use super::model::SortKey;
use crate::text;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Col {
    Name,
    Pid,
    Cpu,
    Memory,
    Io,
    Gpu,
    Net,
    Threads,
    Handles,
    /// Private bytes: what the process committed for itself.
    Commit,
    PageFile,
    PageFaults,
    DiskRead,
    DiskWrite,
    Priority,
}

impl Col {
    /// Every column, in the order the picker lists them.
    pub const ALL: [Col; 15] = [
        Col::Name,
        Col::Pid,
        Col::Cpu,
        Col::Memory,
        Col::Io,
        Col::Gpu,
        Col::Net,
        Col::Threads,
        Col::Handles,
        Col::Commit,
        Col::PageFile,
        Col::PageFaults,
        Col::DiskRead,
        Col::DiskWrite,
        Col::Priority,
    ];

    /// The name the saved state uses.
    pub fn key(self) -> &'static str {
        match self {
            Col::Name => "name",
            Col::Pid => "pid",
            Col::Cpu => "cpu",
            Col::Memory => "mem",
            Col::Io => "io",
            Col::Gpu => "gpu",
            Col::Net => "net",
            Col::Threads => "threads",
            Col::Handles => "handles",
            Col::Commit => "commit",
            Col::PageFile => "pagefile",
            Col::PageFaults => "faults",
            Col::DiskRead => "read",
            Col::DiskWrite => "write",
            Col::Priority => "priority",
        }
    }

    pub fn from_key(key: &str) -> Option<Col> {
        Col::ALL.into_iter().find(|c| c.key() == key)
    }

    pub fn title(self) -> &'static str {
        match self {
            Col::Name => text::col_name(),
            Col::Pid => text::col_pid(),
            Col::Cpu => text::col_cpu(),
            Col::Memory => text::col_memory(),
            Col::Io => text::col_io(),
            Col::Gpu => text::col_gpu(),
            Col::Net => text::col_network(),
            Col::Threads => text::col_threads(),
            Col::Handles => text::col_handles(),
            Col::Commit => text::col_commit(),
            Col::PageFile => text::col_page_file(),
            Col::PageFaults => text::col_page_faults(),
            Col::DiskRead => text::col_disk_read(),
            Col::DiskWrite => text::col_disk_write(),
            Col::Priority => text::priority(),
        }
    }

    pub fn width(self) -> f32 {
        match self {
            Col::Name => 300.0,
            Col::Pid => 80.0,
            // room for the chart that sits beside the number
            Col::Cpu => 110.0,
            Col::Memory => 130.0,
            Col::Io | Col::DiskRead | Col::DiskWrite => 110.0,
            Col::Gpu => 90.0,
            Col::Net => 100.0,
            Col::Threads | Col::Handles | Col::PageFaults => 90.0,
            Col::Commit | Col::PageFile => 110.0,
            Col::Priority => 120.0,
        }
    }

    pub fn sort(self) -> SortKey {
        match self {
            Col::Name => SortKey::Name,
            Col::Pid => SortKey::Pid,
            Col::Cpu => SortKey::Cpu,
            Col::Memory => SortKey::Memory,
            Col::Io => SortKey::Io,
            Col::Gpu => SortKey::Gpu,
            Col::Net => SortKey::Net,
            Col::Threads => SortKey::Threads,
            Col::Handles => SortKey::Handles,
            Col::Commit => SortKey::Commit,
            Col::PageFile => SortKey::PageFile,
            Col::PageFaults => SortKey::PageFaults,
            Col::DiskRead => SortKey::DiskRead,
            Col::DiskWrite => SortKey::DiskWrite,
            Col::Priority => SortKey::Priority,
        }
    }

    /// CPU, memory, I/O, GPU and network: the columns whose cells are filled by load.
    pub fn heat(self) -> bool {
        matches!(self, Col::Cpu | Col::Memory | Col::Io | Col::Gpu | Col::Net)
    }

    /// On until the user turns it off: Task Manager's own.
    pub fn default_on(self) -> bool {
        matches!(self, Col::Name | Col::Pid | Col::Cpu | Col::Memory | Col::Io | Col::Gpu | Col::Net)
    }

    /// The name stays: a table of numbers with no name says nothing.
    pub fn pinned(self) -> bool {
        self == Col::Name
    }
}

/// The columns shown, in order. Always starts with the name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnSet(Vec<Col>);

impl Default for ColumnSet {
    fn default() -> Self {
        Self(Col::ALL.into_iter().filter(|c| c.default_on()).collect())
    }
}

impl ColumnSet {
    pub fn cols(&self) -> &[Col] {
        &self.0
    }

    pub fn contains(&self, c: Col) -> bool {
        self.0.contains(&c)
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// From saved names. A name that is not a column (a file from a newer version) and a repeated one are dropped, the
    /// name column is put first whatever the file says, and a list with no column in it at all gives the default.
    pub fn from_keys<'a>(keys: impl IntoIterator<Item = &'a str>) -> Self {
        let mut cols: Vec<Col> = Vec::new();
        for c in keys.into_iter().filter_map(Col::from_key) {
            if !cols.contains(&c) {
                cols.push(c);
            }
        }
        if cols.is_empty() {
            return Self::default();
        }
        cols.retain(|c| !c.pinned());
        cols.insert(0, Col::Name);
        Self(cols)
    }

    /// The saved names, in order.
    pub fn keys(&self) -> Vec<&'static str> {
        self.0.iter().map(|c| c.key()).collect()
    }

    /// The set with `c` shown or hidden. A column turned on comes last; the name cannot be turned off.
    pub fn toggled(&self, c: Col) -> Self {
        let mut cols = self.0.clone();
        if let Some(at) = cols.iter().position(|x| *x == c) {
            if !c.pinned() {
                cols.remove(at);
            }
        } else {
            cols.push(c);
        }
        Self(cols)
    }

    /// The column at `from` moved to place `to` (by dragging its header). The name stays first, and no place is
    /// outside the table.
    pub fn moved(&self, from: usize, to: usize) -> Self {
        let n = self.0.len();
        if from >= n || to >= n || from == to || from == 0 || to == 0 {
            return self.clone();
        }
        let mut cols = self.0.clone();
        let c = cols.remove(from);
        cols.insert(to, c);
        Self(cols)
    }
}

#[cfg(test)]
mod tests {
    use super::{Col, ColumnSet};

    #[test]
    fn the_default_is_task_managers_columns_with_the_name_first() {
        let d = ColumnSet::default();
        assert_eq!(d.keys(), ["name", "pid", "cpu", "mem", "io", "gpu", "net"]);
        assert!(d.is_default());
    }

    #[test]
    fn the_saved_names_are_unique_and_read_back() {
        for (i, a) in Col::ALL.iter().enumerate() {
            assert_eq!(Col::from_key(a.key()), Some(*a));
            for b in &Col::ALL[i + 1..] {
                assert_ne!(a.key(), b.key());
            }
        }
        let set = ColumnSet::default().toggled(Col::Threads).toggled(Col::Pid);
        assert_eq!(ColumnSet::from_keys(set.keys()), set);
    }

    #[test]
    fn a_damaged_list_falls_back_and_a_strange_one_is_cleaned() {
        assert!(ColumnSet::from_keys([]).is_default());
        assert!(ColumnSet::from_keys(["nope", "", "CPU"]).is_default(), "nothing valid: the default");
        // unknown names and repeats are dropped, the name goes first
        let s = ColumnSet::from_keys(["cpu", "bogus", "cpu", "name", "handles"]);
        assert_eq!(s.keys(), ["name", "cpu", "handles"]);
        // a list without the name still has it
        assert_eq!(ColumnSet::from_keys(["mem"]).keys(), ["name", "mem"]);
    }

    #[test]
    fn a_column_turned_on_comes_last_and_the_name_cannot_be_turned_off() {
        let s = ColumnSet::default().toggled(Col::Handles);
        assert_eq!(s.cols().last(), Some(&Col::Handles));
        assert!(!s.toggled(Col::Handles).contains(Col::Handles));
        assert!(s.toggled(Col::Name).contains(Col::Name));
        assert_eq!(s.toggled(Col::Name), s);
    }

    #[test]
    fn dragging_a_header_moves_it_but_never_the_name_and_never_off_the_table() {
        let s = ColumnSet::default();
        let moved = s.moved(3, 1);
        assert_eq!(moved.keys(), ["name", "mem", "pid", "cpu", "io", "gpu", "net"]);
        assert_eq!(s.moved(0, 3), s, "the name is pinned");
        assert_eq!(s.moved(3, 0), s, "and nothing goes in front of it");
        assert_eq!(s.moved(2, 99), s);
        assert_eq!(s.moved(99, 2), s);
        assert_eq!(s.moved(2, 2), s);
    }

    #[test]
    fn every_column_sorts_by_a_key_of_its_own() {
        for c in Col::ALL {
            let k = c.sort();
            assert_eq!(Col::ALL.iter().filter(|o| o.sort() == k).count(), 1, "{:?}", c);
        }
    }
}
