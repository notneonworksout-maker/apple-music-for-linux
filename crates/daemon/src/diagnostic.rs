//! Offline diagnostic only. No session bus, IPC listener or browser launch.
use serde_json::json;
fn metric(text: &str, label: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key != label { return None; }
        value.split_whitespace().next()?.parse().ok()
    })
}

pub(crate) fn report() -> serde_json::Value {
    let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    json!({"scope":"native daemon only, offline diagnostic; excludes GTK and browser",
        "pss_kib":metric(&rollup,"Pss"), "rss_kib":metric(&rollup,"Rss"),
        "threads":metric(&status,"Threads"), "browser_included":false,
        "playback_tested":false})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_metric_only_and_unknown_when_absent() {
        assert_eq!(metric("Pss_Anon: 123 kB\nPss: 432 kB\n", "Pss"),Some(432));
        assert_eq!(metric("Rss: 31 kB\n", "Pss"),None);
    }
}
