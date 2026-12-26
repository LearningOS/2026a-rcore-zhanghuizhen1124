use super::{
    block_cache_sync_all, get_block_cache, BlockDevice, DirEntry, DiskInode, DiskInodeType,
    EasyFileSystem, DIRENT_SZ,
};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use spin::{Mutex, MutexGuard};
/// Virtual filesystem layer over easy-fs
pub struct Inode {
    block_id: usize,
    block_offset: usize,
    fs: Arc<Mutex<EasyFileSystem>>,
    block_device: Arc<dyn BlockDevice>,
    tracked_id: Option<u32>,
}

impl Inode {
    /// Create a vfs inode
    pub fn new(
        block_id: u32,
        block_offset: usize,
        fs: Arc<Mutex<EasyFileSystem>>,
        block_device: Arc<dyn BlockDevice>,
    ) -> Self {
        Self {
            block_id: block_id as usize,
            block_offset,
            fs,
            block_device,
            tracked_id: None,
        }
    }
    // All handles to the same file share one inode object. The filesystem
    // holds only a weak reference so the last handle can reclaim an orphan.
    fn open_inode(fs: &Arc<Mutex<EasyFileSystem>>, guard: &mut MutexGuard<EasyFileSystem>, id: u32) -> Arc<Self> {
        if let Some(inode) = guard.open_inodes.get(&id).and_then(|weak| weak.upgrade()) {
            return inode;
        }
        let (block, offset) = guard.get_disk_inode_pos(id);
        let mut inode = Self::new(block, offset, fs.clone(), guard.block_device.clone());
        inode.tracked_id = Some(id);
        let inode = Arc::new(inode);
        guard.open_inodes.insert(id, Arc::downgrade(&inode));
        inode
    }

    /// Call a function over a disk inode to read it
    fn read_disk_inode<V>(&self, f: impl FnOnce(&DiskInode) -> V) -> V {
        get_block_cache(self.block_id, Arc::clone(&self.block_device))
            .lock()
            .read(self.block_offset, f)
    }
    /// Call a function over a disk inode to modify it
    fn modify_disk_inode<V>(&self, f: impl FnOnce(&mut DiskInode) -> V) -> V {
        get_block_cache(self.block_id, Arc::clone(&self.block_device))
            .lock()
            .modify(self.block_offset, f)
    }
    /// Find inode under a disk inode by name
    fn find_inode_id(&self, name: &str, disk_inode: &DiskInode) -> Option<u32> {
        // assert it is a directory
        assert!(disk_inode.is_dir());
        let file_count = (disk_inode.size as usize) / DIRENT_SZ;
        let mut dirent = DirEntry::empty();
        for i in 0..file_count {
            assert_eq!(
                disk_inode.read_at(DIRENT_SZ * i, dirent.as_bytes_mut(), &self.block_device,),
                DIRENT_SZ,
            );
            if dirent.name() == name {
                return Some(dirent.inode_id() as u32);
            }
        }
        None
    }
    /// Find inode under current inode by name
    pub fn find(&self, name: &str) -> Option<Arc<Inode>> {
        let mut fs = self.fs.lock();
        let id = self.read_disk_inode(|disk_inode| self.find_inode_id(name, disk_inode))?;
        Some(Self::open_inode(&self.fs, &mut fs, id))
    }
    /// Increase the size of a disk inode
    fn increase_size(
        &self,
        new_size: u32,
        disk_inode: &mut DiskInode,
        fs: &mut MutexGuard<EasyFileSystem>,
    ) {
        if new_size < disk_inode.size {
            return;
        }
        let blocks_needed = disk_inode.blocks_num_needed(new_size);
        let mut v: Vec<u32> = Vec::new();
        for _ in 0..blocks_needed {
            v.push(fs.alloc_data());
        }
        disk_inode.increase_size(new_size, v, &self.block_device);
    }
    /// Create inode under current inode by name
    pub fn create(&self, name: &str) -> Option<Arc<Inode>> {
        if name.is_empty() || name.len() >= 28 || name.contains('/') { return None; }
        let mut fs = self.fs.lock();
        let op = |root_inode: &DiskInode| {
            // assert it is a directory
            assert!(root_inode.is_dir());
            // has the file been created?
            self.find_inode_id(name, root_inode)
        };
        if self.read_disk_inode(op).is_some() {
            return None;
        }
        // create a new file
        // alloc a inode with an indirect block
        let new_inode_id = fs.alloc_inode();
        // initialize inode
        let (new_inode_block_id, new_inode_block_offset) = fs.get_disk_inode_pos(new_inode_id);
        get_block_cache(new_inode_block_id as usize, Arc::clone(&self.block_device))
            .lock()
            .modify(new_inode_block_offset, |new_inode: &mut DiskInode| {
                new_inode.initialize(DiskInodeType::File);
            });
        self.modify_disk_inode(|root_inode| {
            let count = root_inode.size as usize / DIRENT_SZ;
            let mut slot = count;
            for i in 0..count {
                let mut entry = DirEntry::empty();
                root_inode.read_at(i * DIRENT_SZ, entry.as_bytes_mut(), &self.block_device);
                if entry.name().is_empty() { slot = i; break; }
            }
            if slot == count { self.increase_size(((count + 1) * DIRENT_SZ) as u32, root_inode, &mut fs); }
            root_inode.write_at(slot * DIRENT_SZ, DirEntry::new(name, new_inode_id).as_bytes(), &self.block_device);
        });

        block_cache_sync_all();
        Some(Self::open_inode(&self.fs, &mut fs, new_inode_id))
        // release efs lock automatically by compiler
    }
    /// List inodes under current inode
    pub fn ls(&self) -> Vec<String> {
        let _fs = self.fs.lock();
        self.read_disk_inode(|disk_inode| {
            let file_count = (disk_inode.size as usize) / DIRENT_SZ;
            let mut v: Vec<String> = Vec::new();
            for i in 0..file_count {
                let mut dirent = DirEntry::empty();
                assert_eq!(
                    disk_inode.read_at(i * DIRENT_SZ, dirent.as_bytes_mut(), &self.block_device,),
                    DIRENT_SZ,
                );
                if !dirent.name().is_empty() { v.push(String::from(dirent.name())); }
            }
            v
        })
    }
    /// Read data from current inode
    pub fn read_at(&self, offset: usize, buf: &mut [u8]) -> usize {
        let _fs = self.fs.lock();
        self.read_disk_inode(|disk_inode| disk_inode.read_at(offset, buf, &self.block_device))
    }
    /// Write data to current inode
    pub fn write_at(&self, offset: usize, buf: &[u8]) -> usize {
        let mut fs = self.fs.lock();
        let size = self.modify_disk_inode(|disk_inode| {
            self.increase_size((offset + buf.len()) as u32, disk_inode, &mut fs);
            disk_inode.write_at(offset, buf, &self.block_device)
        });
        block_cache_sync_all();
        size
    }
    /// Clear the data in current inode
    pub fn clear(&self) {
        let mut fs = self.fs.lock();
        self.modify_disk_inode(|disk_inode| {
            let size = disk_inode.size;
            let data_blocks_dealloc = disk_inode.clear_size(&self.block_device);
            assert!(data_blocks_dealloc.len() == DiskInode::total_blocks(size) as usize);
            for data_block in data_blocks_dealloc.into_iter() {
                fs.dealloc_data(data_block);
            }
        });
        block_cache_sync_all();
    }
}

impl Inode {
    /// Create an additional directory entry referring to the same inode.
    pub fn link(&self, old: &str, new: &str) -> bool {
        if old.is_empty() || new.is_empty() || new.len() >= 28 || new.contains('/') { return false; }
        let mut fs = self.fs.lock();
        let id = match self.read_disk_inode(|root| {
            if self.find_inode_id(new, root).is_some() { None } else { self.find_inode_id(old, root) }
        }) { Some(id) => id, None => return false };
        self.modify_disk_inode(|root| {
            let count = root.size as usize / DIRENT_SZ;
            let mut slot = count;
            for i in 0..count {
                let mut entry = DirEntry::empty();
                root.read_at(i * DIRENT_SZ, entry.as_bytes_mut(), &self.block_device);
                if entry.name().is_empty() { slot = i; break; }
            }
            if slot == count { self.increase_size(((count + 1) * DIRENT_SZ) as u32, root, &mut fs); }
            root.write_at(slot * DIRENT_SZ, DirEntry::new(new, id).as_bytes(), &self.block_device);
        });
        block_cache_sync_all();
        true
    }

    /// Remove a directory entry. Existing open inodes remain usable.
    pub fn unlink(&self, name: &str) -> bool {
        if name.is_empty() { return false; }
        let mut fs = self.fs.lock();
        let removed = self.modify_disk_inode(|root| {
            let count = root.size as usize / DIRENT_SZ;
            for i in 0..count {
                let mut entry = DirEntry::empty();
                root.read_at(i * DIRENT_SZ, entry.as_bytes_mut(), &self.block_device);
                if entry.name() == name {
                    let id = entry.inode_id();
                    root.write_at(i * DIRENT_SZ, DirEntry::empty().as_bytes(), &self.block_device);
                    return Some(id);
                }
            }
            None
        });
        if let Some(id) = removed {
            if fs.open_inodes.get(&id).map_or(true, |weak| weak.strong_count() == 0) {
                fs.open_inodes.remove(&id);
                Self::reclaim_if_unlinked(&mut fs, id);
            }
            block_cache_sync_all();
            true
        } else {
            false
        }
    }

    fn link_count(fs: &EasyFileSystem, id: u32) -> u32 {
        let (block, offset) = fs.get_disk_inode_pos(0);
        get_block_cache(block as usize, fs.block_device.clone()).lock().read(offset, |disk: &DiskInode| {
            let mut count = 0;
            for i in 0..disk.size as usize / DIRENT_SZ {
                let mut entry = DirEntry::empty();
                disk.read_at(i * DIRENT_SZ, entry.as_bytes_mut(), &fs.block_device);
                if !entry.name().is_empty() && entry.inode_id() == id { count += 1; }
            }
            count
        })
    }

    fn reclaim_if_unlinked(fs: &mut EasyFileSystem, id: u32) {
        if id == 0 || Self::link_count(fs, id) != 0 { return; }
        let (block, offset) = fs.get_disk_inode_pos(id);
        let blocks = get_block_cache(block as usize, fs.block_device.clone())
            .lock().modify(offset, |disk: &mut DiskInode| disk.clear_size(&fs.block_device));
        for block in blocks { fs.dealloc_data(block); }
        fs.inode_bitmap.dealloc(&fs.block_device, id as usize);
    }

    /// Return the inode number and the number of directory links.
    pub fn stat_links(&self) -> (u32, u32) {
        let fs = self.fs.lock();
        let id = fs.inode_id(self.block_id as u32, self.block_offset);
        (id, Self::link_count(&fs, id))
    }
}

impl Drop for Inode {
    fn drop(&mut self) {
        if let Some(id) = self.tracked_id {
            let mut fs = self.fs.lock();
            let is_current = fs.open_inodes.get(&id)
                .map_or(false, |weak| core::ptr::eq(weak.as_ptr(), self));
            if is_current {
                fs.open_inodes.remove(&id);
                Self::reclaim_if_unlinked(&mut fs, id);
                block_cache_sync_all();
            }
        }
    }
}
#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use alloc::vec;
    use spin::Mutex;

    struct MemoryDevice(Mutex<Vec<[u8; crate::BLOCK_SZ]>>);

    impl BlockDevice for MemoryDevice {
        fn read_block(&self, id: usize, buf: &mut [u8]) {
            buf.copy_from_slice(&self.0.lock()[id]);
        }
        fn write_block(&self, id: usize, buf: &[u8]) {
            self.0.lock()[id].copy_from_slice(buf);
        }
    }

    #[test]
    fn unlink_reclaims_only_after_last_open_handle() {
        let device = Arc::new(MemoryDevice(Mutex::new(vec![[0; crate::BLOCK_SZ]; 8192])));
        let fs = EasyFileSystem::create(device, 8192, 1);
        let root = EasyFileSystem::root_inode(&fs);
        let file = root.create("first").unwrap();
        let id = file.stat_links().0;
        assert_eq!(file.write_at(0, b"contents"), 8);
        assert!(root.link("first", "second"));
        let other = root.find("second").unwrap();
        assert!(Arc::ptr_eq(&file, &other));
        assert!(root.unlink("first"));
        assert_eq!(file.stat_links().1, 1);
        assert!(root.unlink("second"));
        assert_eq!(file.stat_links().1, 0);
        drop(file);
        let mut buf = [0; 8];
        assert_eq!(other.read_at(0, &mut buf), 8);
        assert_eq!(&buf, b"contents");
        let before_close = root.create("before").unwrap();
        assert_ne!(before_close.stat_links().0, id);
        drop(other);
        let after_close = root.create("after").unwrap();
        assert_eq!(after_close.stat_links().0, id);
        assert_eq!(after_close.read_at(0, &mut buf), 0);
    }
}
