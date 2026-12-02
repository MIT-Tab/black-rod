use std::{fs, path::Path};

use serde_json::{Value, json};

use super::{
    people::{profile, school},
    tournament_audit::tournament,
};
use crate::support;

const PEOPLE: [&str; 4] = ["Álex O'Malley", "Bailey Glass", "Çasey Hill", "Drew Holt"];
const ROLES: [&str; 4] = ["PM", "MG", "LO", "MO"];

fn json_backup(root: &Path) {
    let directory = root.join("tournament/1665094650");
    fs::create_dir_all(&directory).unwrap();
    let mut rows = Vec::new();
    for (i, name) in PEOPLE.into_iter().enumerate() {
        rows.push(json!({"model":"tab.debater","pk":i+1,"fields":{"name":name}}));
        let role = ["mg", "pm", "mo", "lo"][i];
        rows.push(json!({"model":"tab.roundstats","pk":i+1,"fields":{"round":1,"debater":i+1,"debater_role":role}}));
    }
    rows.extend([
        json!({"model":"tab.team","pk":11,"fields":{"debaters":[1,2]}}),
        json!({"model":"tab.team","pk":12,"fields":{"debaters":[3,4]}}),
        json!({"model":"tab.round","pk":1,"fields":{"round_number":1,"gov_team":11,"opp_team":12}}),
    ]);
    fs::write(
        directory.join("final-backup.json"),
        serde_json::to_vec(&rows).unwrap(),
    )
    .unwrap();
}

fn sql_backup(root: &Path) {
    let directory = root.join("other-tournament/1665094651");
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("before_pairing-fixture.dump.sql"), r"
CREATE TABLE `tab_debater` (
  `id` int NOT NULL,
  `name` varchar(128) NOT NULL
) ENGINE=InnoDB;
INSERT INTO `tab_debater` VALUES (1,'Álex O\'Malley'),(2,'Bailey Glass'),(3,'Çasey Hill'),(4,'Drew Holt');
INSERT INTO `tab_team_debaters` (`team_id`, `debater_id`) VALUES (1,1),(1,2),(2,4),(2,3);
INSERT INTO `tab_round` (`id`, `gov_team_id`, `opp_team_id`, `round_number`) VALUES (1,1,2,2);
INSERT INTO `tab_roundstats` (`round_id`, `debater_id`, `debater_role`) VALUES (1,1,'mg'),(1,2,'pm'),(1,3,'lo'),(1,4,'mo');
").unwrap();
}

#[tokio::test]
async fn speaker_position_command_reads_json_and_sql_backups_without_mutating_rounds() {
    let (directory, pool) = support::empty_sqlite().await;
    let campus = school(&pool, "Backup School").await;
    let event = tournament(&pool, "Archived Tournament", campus).await;
    sqlx::raw_sql("INSERT INTO core_team (id,name,short_name,synthetic) VALUES (1,'Government','Gov',FALSE),(2,'Opposition','Opp',FALSE)")
        .execute(&pool).await.unwrap();
    let mut debaters = [0; 4];
    let mut aliases = [0; 4];
    for (index, name) in PEOPLE.into_iter().enumerate() {
        let person = profile(&pool, name, campus, None).await;
        debaters[index] = person;
        aliases[index] = sqlx::query_scalar(
            "INSERT INTO core_debateralias (source_name,normalized_name,debater_id,created_at,updated_at)
             VALUES ($1,$2,$3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING CAST(id AS BIGINT)",
        ).bind(name).bind(name.to_lowercase()).bind(person).fetch_one(&pool).await.unwrap();
        sqlx::query("INSERT INTO core_team_debaters (team_id,debater_id) VALUES ($1,$2)")
            .bind(if index < 2 { 1_i64 } else { 2 })
            .bind(person)
            .execute(&pool)
            .await
            .unwrap();
    }
    for (number, source_name) in [
        (1_i64, Some("tournament-1665094650.json")),
        (2, Some("1665094651")),
        (3, None),
        (4, Some("missing-1665094652.json")),
    ] {
        let ballot = sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_round (round_number,victor,gov_id,opp_id,tournament_id,import_key,import_origin,metadata,round_label,stage)
             VALUES ($1,1,1,2,$2,$3,'file_backup','{}',$4,'prelim') RETURNING CAST(id AS BIGINT)",
        ).bind(number).bind(event).bind(format!("source-round-{number}")).bind(format!("P{number}")).fetch_one(&pool).await.unwrap();
        let metadata = sqlx::query_scalar::<_, i64>(
            "INSERT INTO core_importedroundmetadata (raw_result_code,raw_outcome_text,round_id,gov_1_alias_id,gov_2_alias_id,opp_1_alias_id,opp_2_alias_id)
             VALUES ('','',$1,$2,$3,$4,$5) RETURNING CAST(id AS BIGINT)",
        ).bind(ballot).bind(aliases[0]).bind(aliases[1]).bind(aliases[2]).bind(aliases[3]).fetch_one(&pool).await.unwrap();
        if let Some(file) = source_name {
            let source = sqlx::query_scalar::<_, i64>(
                "INSERT INTO core_tournamentimport (import_type,original_file_name,source_hash,imported_at,tournament_id)
                 VALUES ('file_backup',$1,$1,CURRENT_TIMESTAMP,$2) RETURNING CAST(id AS BIGINT)",
            ).bind(file).bind(event).fetch_one(&pool).await.unwrap();
            sqlx::query("INSERT INTO core_importedroundmetadata_sources (importedroundmetadata_id,tournamentimport_id) VALUES ($1,$2)")
                .bind(metadata).bind(source).execute(&pool).await.unwrap();
        }
        for (index, (person, role)) in debaters.into_iter().zip(ROLES).enumerate() {
            sqlx::query("INSERT INTO core_roundstats (speaks,ranks,debater_role,debater_id,round_id,metadata,score_index,source_status,stage)
                VALUES (26.125,$1,$2,$3,$4,$5,1,'legacy-import','prelim')")
                .bind(index as i64 + 1).bind(role).bind(person).bind(ballot).bind(json!({"source":index+1}).to_string()).execute(&pool).await.unwrap();
        }
    }
    let backup_root = directory.path().join("backups");
    json_backup(&backup_root);
    sql_backup(&backup_root);
    let amendments = directory.path().join("review/amendments.json");
    let report = directory.path().join("review/report.json");
    let state = support::state(pool.clone());
    let snapshot = || async {
        sqlx::query_as::<_, (i64,i64,String,String)>("SELECT CAST(round_id AS BIGINT),CAST(debater_id AS BIGINT),debater_role,CAST(speaks AS TEXT) FROM core_roundstats ORDER BY id").fetch_all(&pool).await.unwrap()
    };
    let original = snapshot().await;
    state
        .run_command(
            "generate_speaker_position_amendments",
            &[
                format!("--source-root={}", backup_root.display()),
                format!("--output={}", amendments.display()),
                format!("--report={}", report.display()),
                "--debater-name=ÁLEX O’MALLEY".to_owned(),
            ],
        )
        .await
        .unwrap();
    assert_eq!(snapshot().await, original);
    let doc: Value = serde_json::from_slice(&fs::read(amendments).unwrap()).unwrap();
    let changes = doc["actions"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    for (index, action) in changes.iter().enumerate() {
        assert_eq!(action["type"], "update_round");
        assert_eq!(action["import_key"], format!("source-round-{}", index + 1));
        assert_eq!(
            action["imported_metadata"]["gov_1"]["debater_id"],
            debaters[1]
        );
        assert_eq!(
            action["imported_metadata"]["gov_2"]["debater_id"],
            debaters[0]
        );
        let stats = action["stats"].as_array().unwrap();
        assert_eq!(stats.len(), 4);
        for (position, (stat, role)) in stats
            .iter()
            .zip([
                "MG",
                "PM",
                if index == 0 { "MO" } else { "LO" },
                if index == 0 { "LO" } else { "MO" },
            ])
            .enumerate()
        {
            assert_eq!(stat["debater_id"], debaters[position]);
            assert_eq!(stat["debater_role"], role);
            assert_eq!(stat["speaks"], "26.1250");
            assert_eq!(stat["ranks"], format!("{}.0000", position + 1));
            assert_eq!(stat["source_status"], "legacy-import");
            assert_eq!(stat["metadata"]["source"], position + 1);
        }
    }
    let report: Value = serde_json::from_slice(&fs::read(report).unwrap()).unwrap();
    assert_eq!(report["summary"]["target_rounds"], 4);
    assert_eq!(report["summary"]["actions_written"], 2);
    let statuses: Vec<_> = report["rounds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        statuses,
        [
            "patched",
            "patched",
            "missing_file_backup_import",
            "missing_backup_file"
        ]
    );
}
