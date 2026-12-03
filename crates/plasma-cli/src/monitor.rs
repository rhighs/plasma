use std::{env, path::PathBuf};

pub(super) async fn exec(args: &[String]) -> Result<u8, String> {
    let [sid, name] = args else {
        return Err("usage: plasma _monitor-tick SID NAME".into());
    };
    let data = env::var_os("PLASMA_MONITOR_DATA")
        .map(PathBuf::from)
        .or_else(plasma_store::default_dir)
        .ok_or("set HOME or XDG_DATA_HOME")?;
    plasma_kernel::monitor::jobs_api::tick(&data, sid, name)
        .await
        .map(|()| 0)
        .map_err(|e| e.to_string())
}
