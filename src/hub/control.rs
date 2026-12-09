use crate::config::{now_ts, sha256_hex};
use anyhow::Result;
use rand::{rngs::OsRng, RngCore};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use ulid::Ulid;

pub const SESSION_TTL: i64 = 12 * 3600;
const ENROLL_TTL: i64 = 300;

#[derive(Clone)]
pub struct Control(PathBuf);

#[derive(Serialize)]
pub struct Account {
    pub user_id: String,
    pub username: String,
    pub role: String,
}

#[derive(Serialize)]
pub struct AdminUser {
    pub user_id: String,
    pub username: String,
    pub role: String,
    pub status: String,
    pub machine_count: usize,
    pub created_at: i64,
}

#[derive(Serialize)]
pub struct PairCode {
    pub code: String,
    pub expires_at: i64,
}

#[derive(Deserialize)]
pub struct EnrollMachine {
    pub code: String,
    pub os_type: String,
    pub arch: String,
}

#[derive(Serialize, Deserialize)]
pub struct MachineSecret {
    pub user_id: String,
    pub machine_id: String,
    pub machine_key: String,
}

pub struct MachineIdentity {
    pub user_id: String,
    pub machine_id: String,
    pub os_type: String,
}

#[derive(Serialize)]
pub struct Machine {
    pub machine_id: String,
    pub name: String,
    pub os_type: String,
    pub arch: String,
    pub collector_enabled: bool,
    pub detected_agents: Vec<String>,
    pub last_seen_at: Option<i64>,
    pub status: &'static str,
}

#[derive(Deserialize)]
pub struct MachinePatch {
    pub name: Option<String>,
    pub collector_enabled: Option<bool>,
}

impl Control {
    pub fn new(root: &Path) -> Result<Self> {
        std::fs::create_dir_all(root)?;
        let control = Self(root.join("control_plane.db"));
        let db = control.connect()?;
        db.execute_batch(include_str!("control.sql"))?;
        Self::migrate_users(&db)?;
        Ok(control)
    }

    fn migrate_users(db: &Connection) -> Result<()> {
        let mut stmt = db.prepare("PRAGMA table_info(users)")?;
        let cols: Vec<String> = stmt
            .query_map([], |r| r.get(1))?
            .filter_map(|r| r.ok())
            .collect();
        if !cols.iter().any(|c| c == "role") {
            db.execute("ALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT 'user'", [])?;
            db.execute(
                "UPDATE users SET role = 'admin' WHERE user_id = (SELECT user_id FROM users ORDER BY created_at ASC LIMIT 1)",
                [],
            )?;
        }
        if !cols.iter().any(|c| c == "status") {
            db.execute("ALTER TABLE users ADD COLUMN status TEXT NOT NULL DEFAULT 'active'", [])?;
        }
        Ok(())
    }

    fn connect(&self) -> Result<Connection> {
        let db = Connection::open(&self.0)?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000; PRAGMA cache_size=-8000; PRAGMA temp_store=MEMORY;",
        )?;
        Ok(db)
    }

    pub fn insert_user(&self, username: &str, hash: &str) -> Result<Option<Account>> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing_count: i64 = tx.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?;
        let role = if existing_count == 0 { "admin" } else { "user" };
        let user_id = format!("usr_{}", Ulid::new());
        let added = tx.execute(
            "INSERT INTO users (user_id, username, password_hash, role, status, created_at)
             VALUES (?1, ?2, ?3, ?4, 'active', ?5) ON CONFLICT(username) DO NOTHING",
            params![user_id, username, hash, role, now_ts()],
        )?;
        tx.commit()?;
        Ok((added != 0).then(|| Account {
            user_id,
            username: username.to_owned(),
            role: role.to_owned(),
        }))
    }

    pub fn credentials(&self, name: &str) -> Result<Option<(Account, String)>> {
        Ok(self
            .connect()?
            .query_row(
                "SELECT user_id, username, role, password_hash FROM users WHERE username=?1 AND status='active'",
                [name],
                |r| {
                    Ok((
                        Account {
                            user_id: r.get(0)?,
                            username: r.get(1)?,
                            role: r.get(2)?,
                        },
                        r.get(3)?,
                    ))
                },
            )
            .optional()?)
    }

    pub fn create_session(&self, user: &Account) -> Result<String> {
        let db = self.connect()?;
        let now = now_ts();
        let token = secret("ams_", 32);
        db.execute("DELETE FROM browser_sessions WHERE expires_at<=?1", [now])?;
        db.execute(
            "INSERT INTO browser_sessions VALUES (?1,?2,?3)",
            params![sha256_hex(&token), user.user_id, now + SESSION_TTL],
        )?;
        Ok(token)
    }

    pub fn session(&self, token: &str) -> Result<Option<Account>> {
        Ok(self
            .connect()?
            .query_row(
                "SELECT u.user_id, u.username, u.role FROM browser_sessions s JOIN users u USING(user_id)
                 WHERE token_hash=?1 AND expires_at>?2 AND u.status='active'",
                params![sha256_hex(token), now_ts()],
                |r| {
                    Ok(Account {
                        user_id: r.get(0)?,
                        username: r.get(1)?,
                        role: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn update_password(&self, user_id: &str, new_hash: &str) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE users SET password_hash=?1 WHERE user_id=?2",
            params![new_hash, user_id],
        )?;
        tx.execute("DELETE FROM browser_sessions WHERE user_id=?1", [user_id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_users(&self) -> Result<Vec<AdminUser>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(
            "SELECT u.user_id, u.username, u.role, u.status, u.created_at,
                    (SELECT COUNT(*) FROM machines m WHERE m.user_id = u.user_id AND m.revoked_at IS NULL)
             FROM users u ORDER BY u.created_at ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(AdminUser {
                    user_id: r.get(0)?,
                    username: r.get(1)?,
                    role: r.get(2)?,
                    status: r.get(3)?,
                    created_at: r.get(4)?,
                    machine_count: r.get::<_, i64>(5)?.max(0) as usize,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn set_user_status(&self, user_id: &str, active: bool) -> Result<bool> {
        let status = if active { "active" } else { "disabled" };
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let updated = tx.execute(
            "UPDATE users SET status=?1 WHERE user_id=?2",
            params![status, user_id],
        )?;
        if !active {
            tx.execute("DELETE FROM browser_sessions WHERE user_id=?1", [user_id])?;
        }
        tx.commit()?;
        Ok(updated > 0)
    }

    pub fn end_session(&self, token: &str) -> Result<()> {
        self.connect()?.execute(
            "DELETE FROM browser_sessions WHERE token_hash=?1",
            [sha256_hex(token)],
        )?;
        Ok(())
    }

    pub fn create_code(&self, user: &str, name: &str) -> Result<PairCode> {
        let db = self.connect()?;
        let now = now_ts();
        let code = secret("AMP-", 16);
        let expires_at = now + ENROLL_TTL;
        db.execute("DELETE FROM enroll_codes WHERE expires_at<=?1", [now])?;
        db.execute(
            "INSERT INTO enroll_codes(code_hash,user_id,name,expires_at) VALUES (?1,?2,?3,?4)",
            params![sha256_hex(&code), user, name, expires_at],
        )?;
        Ok(PairCode { code, expires_at })
    }

    pub fn enroll(&self, input: EnrollMachine) -> Result<Option<MachineSecret>> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let code_hash = sha256_hex(&input.code);
        let now = now_ts();
        let Some((user_id, name)) = tx.query_row(
            "SELECT user_id,name FROM enroll_codes WHERE code_hash=?1 AND expires_at>?2 AND machine_id IS NULL",
            params![code_hash, now], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        ).optional()? else { return Ok(None) };
        let machine_id = format!("mch_{}", Ulid::new());
        let machine_key = secret("amk_", 32);
        tx.execute(
            "INSERT INTO machines(machine_id,user_id,name,os_type,arch,token_hash,created_at)
                    VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                machine_id,
                user_id,
                name,
                input.os_type,
                input.arch,
                sha256_hex(&machine_key),
                now
            ],
        )?;
        tx.execute(
            "UPDATE enroll_codes SET machine_id=?2 WHERE code_hash=?1",
            params![code_hash, machine_id],
        )?;
        tx.commit()?;
        Ok(Some(MachineSecret {
            user_id,
            machine_id,
            machine_key,
        }))
    }

    pub fn machine(&self, token: &str) -> Result<Option<MachineIdentity>> {
        Ok(self.connect()?.query_row(
            "SELECT m.user_id, m.machine_id, m.os_type
             FROM machines m JOIN users u ON u.user_id = m.user_id
             WHERE m.token_hash=?1 AND m.revoked_at IS NULL AND u.status='active'",
            [sha256_hex(token)], |r| Ok(MachineIdentity { user_id: r.get(0)?, machine_id: r.get(1)?, os_type: r.get(2)? }),
        ).optional()?)
    }

    pub fn machines(&self, user: &str) -> Result<Vec<Machine>> {
        let db = self.connect()?;
        let mut stmt = db.prepare("SELECT machine_id,name,os_type,arch,collector_enabled,detected_agents,last_seen_at,revoked_at
                                   FROM machines WHERE user_id=?1 ORDER BY created_at DESC, machine_id DESC")?;
        let now = now_ts();
        let machines = stmt
            .query_map([user], |r| {
                let last_seen_at: Option<i64> = r.get(6)?;
                let revoked_at: Option<i64> = r.get(7)?;
                let status = match (revoked_at, last_seen_at) {
                    (Some(_), _) => "revoked",
                    (None, None) => "pending",
                    (None, Some(seen)) if seen >= now - 90 => "online",
                    _ => "offline",
                };
                Ok(Machine {
                    machine_id: r.get(0)?,
                    name: r.get(1)?,
                    os_type: r.get(2)?,
                    arch: r.get(3)?,
                    collector_enabled: r.get(4)?,
                    detected_agents: serde_json::from_str(&r.get::<_, String>(5)?)
                        .unwrap_or_default(),
                    last_seen_at,
                    status,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(machines)
    }

    pub fn patch(&self, user: &str, machine: &str, patch: MachinePatch) -> Result<bool> {
        Ok(self.connect()?.execute(
            "UPDATE machines SET name=COALESCE(?3,name),collector_enabled=COALESCE(?4,collector_enabled)
             WHERE user_id=?1 AND machine_id=?2 AND revoked_at IS NULL",
            params![user, machine, patch.name, patch.collector_enabled],
        )? != 0)
    }

    pub fn revoke(&self, user: &str, machine: &str) -> Result<bool> {
        Ok(self.connect()?.execute(
            "UPDATE machines SET revoked_at=COALESCE(revoked_at,?3) WHERE user_id=?1 AND machine_id=?2",
            params![user, machine, now_ts()],
        )? != 0)
    }

    pub fn heartbeat(&self, id: &MachineIdentity, agents: &[String]) -> Result<Option<bool>> {
        Ok(self.connect()?.query_row(
            "UPDATE machines SET last_seen_at=?2, detected_agents=?3 WHERE machine_id=?1 AND revoked_at IS NULL RETURNING collector_enabled",
            params![id.machine_id, now_ts(), serde_json::to_string(agents)?], |r| r.get(0),
        ).optional()?)
    }
}

fn secret(prefix: &str, len: usize) -> String {
    let mut bytes = vec![0; len];
    OsRng.fill_bytes(&mut bytes);
    format!("{prefix}{}", hex::encode(bytes))
}

#[cfg(test)]
mod auth_rbac_tests {
    use super::*;

    #[test]
    fn first_user_is_admin_and_disable_revokes_sessions() {
        let dir = std::env::temp_dir().join(format!("amem_rbac_{}", Ulid::new()));
        let ctl = Control::new(&dir).unwrap();
        let admin = ctl.insert_user("alice", "h1").unwrap().unwrap();
        let member = ctl.insert_user("bob", "h2").unwrap().unwrap();
        assert_eq!(admin.role, "admin");
        assert_eq!(member.role, "user");

        let bob_tok = ctl.create_session(&member).unwrap();
        assert!(ctl.session(&bob_tok).unwrap().is_some());

        ctl.update_password(&member.user_id, "h2_new").unwrap();
        assert!(ctl.session(&bob_tok).unwrap().is_none());

        let bob_tok2 = ctl.create_session(&member).unwrap();
        assert!(ctl.set_user_status(&member.user_id, false).unwrap());
        assert!(ctl.session(&bob_tok2).unwrap().is_none());
        assert!(ctl.credentials("bob").unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
