use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
};

use chrono::{SecondsFormat, Utc};
use serde_json::{Value, json};
use sqlx::AnyPool;
use tokio::{fs, io::AsyncWriteExt};

pub(in crate::admin) fn enabled() -> bool {
    std::env::var("ENV").is_ok_and(|mode| mode.trim().eq_ignore_ascii_case("development"))
}

pub(in crate::admin) fn path(root: &Path) -> PathBuf {
    std::env::var("ROUND_AMENDMENTS_FILE")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("apda/round-amendments.local.json"))
}

pub(in crate::admin) async fn append(
    root: &Path,
    action: &Value,
) -> Result<Option<PathBuf>, String> {
    if !enabled() {
        return Ok(None);
    }
    let path = path(root);
    edit(&path, |actions| {
        if let Some(key) = signature(action)
            && actions
                .iter()
                .filter_map(signature)
                .any(|other| other == key)
        {
            return false;
        }
        actions.push(action.clone());
        true
    })
    .await?;
    Ok(Some(path))
}

fn signature(action: &Value) -> Option<(String, i64, i64, String)> {
    if action["type"] != "resolve_synthetic" {
        return None;
    }
    Some((
        super::text(&action["entity_type"]).trim().to_lowercase(),
        super::integer(&action["synthetic_id"])?,
        super::integer(&action["target_id"])?,
        super::text(&action["reason"]),
    ))
}

pub(crate) async fn backfill(
    pool: &AnyPool,
    root: &Path,
    source: &str,
) -> Result<(usize, usize), Box<dyn std::error::Error>> {
    if !enabled() {
        return Ok((0, 0));
    }
    let recorded = sqlx::query_as::<_, (String, i64, i64, String)>(
        "SELECT entity_type,CAST(synthetic_id AS BIGINT),CAST(resolved_to_id AS BIGINT),reason
         FROM core_syntheticresolutionlog WHERE action='resolved' AND source_context ->> 'source' = $1
         ORDER BY created_at,id",
    )
    .bind(source.trim())
    .fetch_all(pool)
    .await?;
    let mut added = 0;
    let mut skipped = 0;
    edit(&path(root), |actions| {
        let mut existing: HashSet<_> = actions.iter().filter_map(signature).collect();
        for (kind, synthetic, target, reason) in recorded {
            let kind = kind.trim().to_lowercase();
            if existing.insert((kind.clone(), synthetic, target, reason.clone())) {
                actions.push(json!({
                    "type":"resolve_synthetic","entity_type":kind,
                    "synthetic_id":synthetic,"target_id":target,"reason":reason,
                }));
                added += 1;
            } else {
                skipped += 1;
            }
        }
        added > 0
    })
    .await?;
    Ok((added, skipped))
}

async fn edit(path: &Path, update: impl FnOnce(&mut Vec<Value>) -> bool) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)
        .await
        .map_err(|error| error.to_string())?;
    let mut lock_path = path.as_os_str().to_owned();
    lock_path.push(".lock");
    let _lock = tokio::task::spawn_blocking(move || {
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let lock = options.open(lock_path)?;
        lock.lock()?;
        Ok::<_, io::Error>(lock)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())?;
    let mut doc = match fs::read(path).await {
        Ok(data) => serde_json::from_slice::<Value>(&data).map_err(|_| {
            format!(
                "Existing amendment file is not valid JSON: {}",
                path.display()
            )
        })?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => json!({"actions":[]}),
        Err(error) => return Err(error.to_string()),
    };
    let fields = doc
        .as_object_mut()
        .ok_or("Existing amendment file must contain a top-level JSON object.")?;
    let list = fields.entry("actions").or_insert(json!([]));
    if list.is_null() {
        *list = json!([]);
    }
    let actions = list
        .as_array_mut()
        .ok_or("Existing amendment file must contain an 'actions' list.")?;
    if !update(actions) {
        return Ok(());
    }
    fields.insert(
        "last_updated_at".into(),
        json!(Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)),
    );
    let contents = crate::django_json::ascii(
        &serde_json::to_string_pretty(&doc).map_err(|error| error.to_string())?,
    );
    let temp = parent.join(format!(
        ".round-amendment-{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let result = async {
        let mut file = options.open(&temp).await?;
        file.write_all(contents.as_bytes()).await?;
        file.write_all(b"\n").await?;
        file.sync_all().await?;
        fs::rename(&temp, path).await
    }
    .await;
    if let Err(error) = result {
        let _ = fs::remove_file(&temp).await;
        return Err(error.to_string());
    }
    Ok(())
}
