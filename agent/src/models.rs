//! Model lists: fetched on demand per provider (never in the background), merged and
//! sorted, cached at `~/.cache/kishi/models.json` so settings opens instantly.

use serde::{Deserialize, Serialize};

use crate::Registry;
use crate::providers::{ModelInfo, Provider, ProviderDef};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderModels {
    pub provider: String,
    pub name: String,
    pub models: Vec<ModelInfo>,
    /// One line when the provider couldn't be listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn sort(models: &mut [ModelInfo]) {
    models.sort_by_key(|m| m.id.to_lowercase());
}

/// List one provider. Custom providers fall back to their configured model ids.
pub fn list_provider(registry: &Registry, def: &ProviderDef) -> ProviderModels {
    let result = registry.lister(def).and_then(|p| p.list_models());
    let (mut models, error) = match result {
        Ok(m) if m.is_empty() && !def.models.is_empty() => (Vec::new(), None),
        Ok(m) => (m, None),
        Err(e) => (Vec::new(), Some(e.0)),
    };
    let error = if models.is_empty() && !def.models.is_empty() { None } else { error };
    if models.is_empty() {
        models = def.models.iter().map(|id| ModelInfo { provider: def.id.clone(), id: id.clone(), name: None, efforts: None }).collect();
    }
    sort(&mut models);
    ProviderModels { provider: def.id.clone(), name: def.name.clone(), models, error }
}

/// List every provider that has credentials (or `only` that one), in parallel, and
/// update the cache.
pub fn list_all(registry: &Registry, only: Option<&str>) -> Vec<ProviderModels> {
    let defs: Vec<ProviderDef> = registry
        .providers()
        .into_iter()
        .filter(|d| match only {
            Some(id) => d.id == id,
            None => registry.has_credentials(d),
        })
        .collect();
    let mut out: Vec<ProviderModels> = std::thread::scope(|s| {
        let handles: Vec<_> = defs.iter().map(|d| s.spawn(move || list_provider(registry, d))).collect();
        handles.into_iter().map(|h| h.join().expect("listing thread")).collect()
    });
    out.sort_by_key(|p| p.name.to_lowercase());
    keep_cached_on_failure(&mut out, &load_cache());
    if only.is_none() {
        save_cache(&out);
    } else {
        let mut cached = load_cache();
        for p in &out {
            cached.retain(|c| c.provider != p.provider);
            cached.push(p.clone());
        }
        cached.sort_by_key(|p| p.name.to_lowercase());
        save_cache(&cached);
    }
    out
}

/// A provider that couldn't be listed keeps its last good models (offline, rate limits,
/// a slow server); the error stays so callers can say the list may be stale.
fn keep_cached_on_failure(fresh: &mut [ProviderModels], cached: &[ProviderModels]) {
    for p in fresh.iter_mut().filter(|p| p.error.is_some() && p.models.is_empty()) {
        if let Some(c) = cached.iter().find(|c| c.provider == p.provider) {
            p.models = c.models.clone();
        }
    }
}

/// All models in one list, grouped by provider name.
pub fn merged(lists: &[ProviderModels]) -> Vec<ModelInfo> {
    let mut v: Vec<_> = lists.to_vec();
    v.sort_by_key(|p| p.name.to_lowercase());
    v.into_iter().flat_map(|p| p.models).collect()
}

fn cache_path() -> std::path::PathBuf {
    crate::paths::cache_dir().join("models.json")
}

/// The levels a listed model accepts, when its provider says per model.
pub fn model_efforts<'a>(lists: &'a [ProviderModels], provider: &str, id: &str) -> Option<&'a [String]> {
    let list = lists.iter().find(|l| l.provider == provider)?;
    list.models.iter().find(|m| m.id == id)?.efforts.as_deref()
}

pub fn load_cache() -> Vec<ProviderModels> {
    std::fs::read_to_string(cache_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save_cache(lists: &[ProviderModels]) {
    let path = cache_path();
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(s) = serde_json::to_string(lists) {
        let _ = std::fs::write(path, s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_is_grouped_and_cache_round_trips() {
        crate::testutil::isolate();
        let m = |p: &str, id: &str| ModelInfo { provider: p.into(), id: id.into(), name: None, efforts: None };
        let lists = vec![
            ProviderModels { provider: "z".into(), name: "Zed".into(), models: vec![m("z", "a")], error: None },
            ProviderModels { provider: "a".into(), name: "Alpha".into(), models: vec![m("a", "b"), m("a", "c")], error: None },
            ProviderModels { provider: "e".into(), name: "Err".into(), models: vec![], error: Some("offline".into()) },
        ];
        let ids: Vec<_> = merged(&lists).iter().map(|x| format!("{}/{}", x.provider, x.id)).collect();
        assert_eq!(ids, vec!["a/b", "a/c", "z/a"]);
        save_cache(&lists);
        assert_eq!(load_cache(), lists);
    }

    #[test]
    fn failed_listing_keeps_the_cached_models() {
        let m = |p: &str, id: &str| ModelInfo { provider: p.into(), id: id.into(), name: None, efforts: None };
        let cached = vec![ProviderModels { provider: "a".into(), name: "A".into(), models: vec![m("a", "x")], error: None }];
        let mut fresh = vec![
            ProviderModels { provider: "a".into(), name: "A".into(), models: vec![], error: Some("offline".into()) },
            ProviderModels { provider: "b".into(), name: "B".into(), models: vec![], error: Some("offline".into()) },
        ];
        keep_cached_on_failure(&mut fresh, &cached);
        assert_eq!((fresh[0].models.len(), fresh[0].error.as_deref()), (1, Some("offline")));
        assert!(fresh[1].models.is_empty());
    }
}
