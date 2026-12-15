use super::super::project_identity::{missing_directory_key, ProjectIndex};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

#[derive(Default, Deserialize, Serialize)]
pub(crate) struct SessionFilter {
    pub workspace_path: Option<String>,
    pub project: Option<String>,
    pub workspace_prefix: Option<String>,
    pub since: Option<i64>,
    pub until: Option<i64>,
}

impl SessionFilter {
    pub fn validate(&self) -> anyhow::Result<()> {
        for s in [&self.workspace_path, &self.workspace_prefix, &self.project]
            .into_iter()
            .flatten()
        {
            anyhow::ensure!(
                !s.trim().is_empty() && s.len() <= 4096 && !s.contains('\0'),
                "Invalid project filter"
            );
        }
        anyhow::ensure!(
            self.since.zip(self.until).is_none_or(|(a, b)| a <= b),
            "since must not exceed until"
        );
        if let Some(p) = &self.workspace_prefix {
            anyhow::ensure!(
                std::path::Path::new(p.trim()).is_absolute()
                    && !p.trim().trim_end_matches(['/', '\\']).is_empty(),
                "Use an absolute workspace_prefix"
            );
        }
        Ok(())
    }

    pub fn resolve(
        &self,
        db: &Connection,
        projects: &ProjectIndex,
    ) -> anyhow::Result<Option<String>> {
        self.validate()?;
        let mut keys: Option<Vec<String>> = None;
        let mut restrict = |path: &str| {
            let scope = projects.scope(Some(path.trim()));
            let mut hashes = scope.hashes;
            hashes.extend(scope.paths.iter().filter_map(|p| missing_directory_key(p)));
            if let Some(ref mut existing) = keys {
                existing.retain(|h| hashes.contains(h));
            } else {
                keys = Some(hashes);
            }
        };
        if let Some(path) = &self.workspace_path {
            restrict(path);
        }
        if let Some(name) = self.project.as_deref().map(str::trim) {
            if let Some(group) = projects.named(name) {
                if let Some(path) = group.paths.first() {
                    restrict(path);
                } else {
                    keys = Some(vec![]);
                }
            } else if std::path::Path::new(name).is_absolute() {
                restrict(name);
            } else {
                // A folder label is a convenience, never a reason to merge unrelated roots.
                let mut stmt=db.prepare("SELECT DISTINCT workspace_path FROM sessions WHERE
                    substr(replace(rtrim(workspace_path,'/\\'),char(92),'/'),-length(?1)-1)='/'||?1 COLLATE NOCASE
                    LIMIT 2")?;
                let paths = stmt
                    .query_map([name], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                match paths.as_slice() {
                    [path] => restrict(path),
                    [] => keys = Some(vec![]),
                    _ => anyhow::bail!("Ambiguous project name. Use workspace_path"),
                }
            }
        }
        let prefix = self.workspace_prefix.as_deref().map(|p| {
            let path = p.trim().trim_end_matches(['/', '\\']).replace('\\', "/");
            if cfg!(windows) {
                path.to_ascii_lowercase()
            } else {
                path
            }
        });
        if keys.is_none() && prefix.is_none() && self.since.is_none() && self.until.is_none() {
            return Ok(None);
        }
        Ok(Some(
            serde_json::json!({"keys":keys,"prefix":prefix,"since":self.since,"until":self.until})
                .to_string(),
        ))
    }
}

// SQL is shared by the list and its counts. Only the bound parameter
// number varies. Match on a path boundary even for literal '%' and '_'.
pub(super) fn predicate(index: u8, filtered: bool) -> String {
    if !filtered {
        return format!("?{index} IS NULL");
    }
    let path = if cfg!(windows) {
        "lower(replace(s.workspace_path,char(92),'/'))"
    } else {
        "s.workspace_path"
    };
    format!("(json_extract(?{index},'$.keys') IS NULL OR s.workspace_hash IN
         (SELECT value FROM json_each(?{index},'$.keys')))
         AND (json_extract(?{index},'$.prefix') IS NULL OR
           instr({path}||'/',json_extract(?{index},'$.prefix')||'/')=1)
         AND (json_extract(?{index},'$.since') IS NULL OR s.last_active_at>=json_extract(?{index},'$.since'))
         AND (json_extract(?{index},'$.until') IS NULL OR s.last_active_at<=json_extract(?{index},'$.until'))")
}
