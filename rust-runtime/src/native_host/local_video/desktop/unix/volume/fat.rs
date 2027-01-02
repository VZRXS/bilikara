// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Linux can renumber FAT and exFAT inodes and immediately reuse the same
//! mount ID. Neither identifies the card across mounts.
use super::*;

const FAT: u32 = libc::MSDOS_SUPER_MAGIC as u32;
const EXFAT: u32 = 0x2011_bab0; // linux/magic.h: EXFAT_SUPER_MAGIC

// Linux dev_t uses 32 bits. Keep the two colliding fallback values
// (including 77:68) out of the filesystem tag field.
pub(super) fn untagged_device(device: u64) -> u64 {
    match u32::try_from(device) {
        Ok(FAT | EXFAT) => device << 32,
        _ => device,
    }
}

fn serial(name: &str) -> Option<u32> {
    let (high, low) = name.split_once('-')?;
    if high.len() != 4
        || low.len() != 4
        || !high
            .bytes()
            .chain(low.bytes())
            .all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let serial = (u32::from_str_radix(high, 16).ok()? << 16) | u32::from_str_radix(low, 16).ok()?;
    (serial != 0).then_some(serial)
}

// Some kernels return the block device number for f_fsid. Do not treat a
// reused USB slot as a volume UUID. Never open the raw device, run a helper,
// or retain a device-to-volume cache.
fn volume_id(fsid: u64, device: u64, lookup: impl FnOnce(u64) -> Option<u32>) -> u64 {
    let packed = (u64::from(libc::major(device)) << 32) | u64::from(libc::minor(device));
    if fsid != 0 && fsid != device && fsid != packed {
        return fsid;
    }
    u64::from(lookup(device).unwrap_or_default())
}

// The by-uuid link can switch to the most recently attached clone. udev's
// per-device record is independent of that link. Ignore unrelated properties
// (including labels whose bytes may not be UTF-8).
fn udev_serial(magic: u32, record: &[u8]) -> Option<u32> {
    fn property<'a>(record: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
        let mut fields = record
            .split(|&b| b == b'\n')
            .filter_map(|line| line.strip_prefix(prefix));
        let field = fields.next()?;
        fields.next().is_none().then_some(field)
    }
    let expected: &[u8] = match magic {
        FAT => b"vfat",
        EXFAT => b"exfat",
        _ => return None,
    };
    if property(record, b"E:ID_FS_TYPE=")? != expected {
        return None;
    }
    serial(std::str::from_utf8(property(record, b"E:ID_FS_UUID=")?).ok()?)
}

fn device_serial(device: u64, magic: u32) -> Option<u32> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = format!(
        "/run/udev/data/b{}:{}",
        libc::major(device),
        libc::minor(device)
    );
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    const LIMIT: u64 = 64 * 1024;
    let mut record = Vec::new();
    let len = file.take(LIMIT + 1).read_to_end(&mut record).ok()?;
    if len > LIMIT as usize {
        return None;
    }
    udev_serial(magic, &record)
}

fn link_serial(device: u64) -> Option<u32> {
    use std::os::unix::fs::FileTypeExt;
    let links = std::fs::read_dir("/dev/disk/by-uuid").ok()?;
    links.flatten().find_map(|entry| {
        let uuid = serial(entry.file_name().to_str()?)?;
        let meta = std::fs::metadata(entry.path()).ok()?;
        (meta.file_type().is_block_device() && meta.rdev() == device).then_some(uuid)
    })
}

#[cfg(target_env = "gnu")]
fn mount_id(fd: libc::c_int, path: &CStr) -> u32 {
    let mut info = std::mem::MaybeUninit::<libc::statx>::zeroed();
    // SAFETY: the name is a live NUL-terminated path or an empty name for a
    // live fd, and the output is a correctly sized Linux statx structure.
    let status = unsafe {
        libc::statx(
            fd,
            path.as_ptr(),
            libc::AT_EMPTY_PATH | libc::AT_SYMLINK_NOFOLLOW,
            libc::STATX_MNT_ID,
            info.as_mut_ptr(),
        )
    };
    if status != 0 {
        return 0;
    }
    // SAFETY: statx succeeded. Only read the requested field if supplied.
    let info = unsafe { info.assume_init() };
    if info.stx_mask & libc::STATX_MNT_ID == 0 {
        return 0;
    }
    info.stx_mnt_id.try_into().unwrap_or_default()
}

// Linux f_fsid occupies only the first 8 bytes. For these filesystems
// store type and mount discriminator in the previously unused half.
pub(super) fn identity(magic: u32, stable: u64, mount: u32) -> Volume {
    let mut volume = [0; 16];
    volume[..8].copy_from_slice(&stable.to_le_bytes());
    if matches!(magic, FAT | EXFAT) {
        volume[8..12].copy_from_slice(&magic.to_le_bytes());
        volume[12..].copy_from_slice(&mount.to_le_bytes());
    }
    volume
}

pub(super) fn identify(
    volume: Volume,
    magic: u32,
    device: u64,
    _fd: libc::c_int,
    _path: &CStr,
) -> Volume {
    if !matches!(magic, FAT | EXFAT) {
        return volume;
    }
    let fsid = u64::from_le_bytes(volume[..8].try_into().unwrap());
    #[cfg(target_env = "gnu")]
    let mount = mount_id(_fd, _path);
    #[cfg(not(target_env = "gnu"))]
    let mount = 0;
    let stable = volume_id(fsid, device, |dev| {
        device_serial(dev, magic).or_else(|| link_serial(dev))
    });
    identity(magic, stable, mount)
}

impl Object {
    // Use only after checking the live grant. The serial is optional evidence
    // on the same mount, never a substitute for an observed serial on rebind.
    pub(in crate::native_host::local_video::desktop) fn on_live_mount(
        mut self,
        saved: Self,
    ) -> Self {
        if self.volume == 0
            && saved.volume != 0
            && saved.fat()
            && self.id[8..] == saved.id[8..]
            && self.id[12..] != [0; 4]
        {
            self.volume = saved.volume;
        }
        self
    }

    pub(in crate::native_host::local_video) fn fat(self) -> bool {
        matches!(
            u32::from_le_bytes(self.id[8..12].try_into().unwrap()),
            FAT | EXFAT
        )
    }

    pub(in crate::native_host::local_video) fn same_fat_volume(self, other: Self) -> bool {
        self.fat()
            && self.volume != 0
            && self.volume == other.volume
            && self.id[8..12] == other.id[8..12]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reused_device_number_is_never_the_card_serial() {
        assert!(!key([0; 16], 17, libc::makedev(77, 68)).fat());
        assert!(!key([0; 16], 17, u64::from(EXFAT)).fat());
        let device = libc::makedev(8, 17);
        let packed = (8_u64 << 32) | 17;
        for fsid in [0, device, packed] {
            assert_eq!(volume_id(fsid, device, |_| None), 0);
            for serial in [0x1234_abcd, 0x7654_fedc] {
                let id = volume_id(fsid, device, |dev| {
                    assert_eq!(dev, device);
                    Some(serial)
                });
                assert_eq!(id, u64::from(serial));
            }
        }
    }

    #[test]
    fn udev_volume_serial_requires_the_matching_type_and_exact_uuid_property() {
        let record = b"E:ID_FS_LABEL=\xff\nE:ID_FS_UUID=BEEF-0001\nE:ID_FS_TYPE=vfat\n";
        assert_eq!(udev_serial(FAT, record), Some(0xbeef_0001));
        assert_eq!(udev_serial(EXFAT, record), None);
        assert_eq!(
            udev_serial(EXFAT, b"E:ID_FS_TYPE=exfat\nE:ID_FS_UUID=1234-abcd\n"),
            Some(0x1234_abcd)
        );
        for invalid in [
            &b"E:ID_FS_UUID=BEEF-0001\n"[..],
            b"E:ID_FS_TYPE=vfat\nE:ID_FS_UUID_ENC=BEEF-0001\n",
            b"E:ID_FS_TYPE=vfat\nE:ID_FS_UUID=0000-0000\n",
            b"E:ID_FS_TYPE=vfat\nE:ID_FS_UUID=BEEF-0001-extra\n",
            b"E:ID_FS_TYPE=vfat\nE:ID_FS_UUID=BEEF-0001\nE:ID_FS_UUID=BEEF-0002\n",
        ] {
            assert_eq!(udev_serial(FAT, invalid), None);
        }
    }

    #[test]
    fn mount_identity_agrees_for_paths_and_live_handles() {
        let file = File::open(".").unwrap();
        let meta = file.metadata().unwrap();
        let device = meta.dev();
        let stable = 0xabe1_0023_4567_8888;
        let fsid = identity(0, stable, 0);
        for magic in [FAT, EXFAT] {
            let fd = identify(fsid, magic, device, file.as_raw_fd(), c"");
            let path = identify(fsid, magic, device, libc::AT_FDCWD, c".");
            assert_eq!(fd, path);
            let obj = key(fd, meta.ino(), device);
            assert!(obj.fat());
            assert_eq!(obj.volume, stable);
            assert_eq!(obj.inode(), meta.ino());
        }
        assert_eq!(identify(fsid, 0xef53, device, file.as_raw_fd(), c""), fsid);
    }

    #[test]
    fn volume_serial_is_exact_and_the_filesystem_type_is_required() {
        assert_eq!(serial("beef-0001"), Some(0xbeef0001));
        for wrong in [
            "0000-0000",
            "BEEF",
            "0001-+100",
            "abcd-12345",
            "ABCD-0001-extra",
        ] {
            assert_eq!(serial(wrong), None);
        }
        assert!(!key(identity(0xef53, 77, 1), 17, 9).fat());
        for magic in [FAT, EXFAT] {
            let original = key(identity(magic, 77, 1), 17, 9);
            assert!(original.same_fat_volume(key(identity(magic, 77, 2), 34, 4)));
            assert!(!original.same_fat_volume(key(identity(magic, 78, 2), 17, 9)));
        }
    }
}
