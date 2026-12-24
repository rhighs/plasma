use std::path::Path;

use plasma_protocol::Client;
use plasma_tui_core::SystemStats;

pub async fn sample(client: &Client, directory: &Path) -> SystemStats {
    let ((disk_available, disk_total), host) =
        tokio::join!(sample_disk(directory), client.resource_status());
    let host = host.unwrap_or_default();
    SystemStats {
        cpu_percent: host.host_cpu_pct,
        memory_percent: host.host_mem_pct,
        disk_available,
        disk_total,
    }
}

#[cfg(unix)]
async fn sample_disk(directory: &Path) -> (Option<u64>, Option<u64>) {
    let dir = directory.to_path_buf();
    tokio::task::spawn_blocking(move || disk(&dir))
        .await
        .unwrap_or((None, None))
}

#[cfg(not(unix))]
async fn sample_disk(_directory: &Path) -> (Option<u64>, Option<u64>) {
    (None, None)
}

#[cfg(unix)]
fn disk(directory: &Path) -> (Option<u64>, Option<u64>) {
    let Ok(stat) = rustix::fs::statvfs(directory) else {
        return (None, None);
    };
    statvfs_bytes(stat.f_frsize, stat.f_bsize, stat.f_bavail, stat.f_blocks)
}

#[cfg(any(unix, test))]
fn statvfs_bytes(frsize: u64, bsize: u64, bavail: u64, blocks: u64) -> (Option<u64>, Option<u64>) {
    let unit = if frsize > 0 { frsize } else { bsize };
    if unit == 0 {
        return (None, None);
    }
    let avail = bavail.checked_mul(unit);
    let total = blocks.checked_mul(unit).filter(|bytes| *bytes > 0);
    let avail = match (avail, total) {
        (Some(a), Some(t)) if a <= t => Some(a),
        (Some(a), None) => Some(a),
        _ => None,
    };
    (avail, total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statvfs_bytes_prefers_frsize_and_rejects_invalid_readings() {
        assert_eq!(
            statvfs_bytes(4096, 8192, 1000, 4000),
            (Some(4_096_000), Some(16_384_000))
        );
        assert_eq!(
            statvfs_bytes(0, 4096, 100, 200),
            (Some(409_600), Some(819_200))
        );
        assert_eq!(statvfs_bytes(0, 0, 100, 200), (None, None));
        assert_eq!(statvfs_bytes(4096, 4096, 300, 200), (None, Some(819_200)));
    }
}
