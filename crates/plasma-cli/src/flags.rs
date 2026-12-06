pub(crate) fn split_flag<'a>(arg: &'a str, short_inline: &[&str]) -> (&'a str, Option<&'a str>) {
    match arg.split_once('=') {
        Some((k, v)) if (k.starts_with("--") && k.len() > 2) || short_inline.contains(&k) => {
            (k, Some(v))
        }
        _ => (arg, None),
    }
}

pub(crate) fn val(
    key: &str,
    inline: Option<&str>,
    it: &mut std::slice::Iter<'_, String>,
    usage: Option<&str>,
) -> Result<String, String> {
    let suffix = usage.map_or_else(String::new, |u| format!("\n{u}"));
    let v = inline
        .map(str::to_owned)
        .or_else(|| it.next().cloned())
        .ok_or_else(|| format!("{key} needs a value{suffix}"))?;
    if v.is_empty() {
        return Err(format!("{key} needs a non-empty value{suffix}"));
    }
    Ok(v)
}

pub(crate) fn no_val(key: &str, inline: Option<&str>, usage: &str) -> Result<(), String> {
    if inline.is_some() {
        return Err(format!("{key} does not take a value\n{usage}"));
    }
    Ok(())
}
