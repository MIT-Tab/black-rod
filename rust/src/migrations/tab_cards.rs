use sqlx::AnyConnection;

use crate::delete_relations::{self, DeleteError};

pub(super) async fn backfill(conn: &mut AnyConnection) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO core_judge (name, source_key, source_tournament_id)
         SELECT DISTINCT j.original_name, 'name:' || j.original_name, r.tournament_id
         FROM core_importedroundjudge j
         JOIN core_importedroundmetadata m ON m.id=j.round_metadata_id
         JOIN core_round r ON r.id=m.round_id
         WHERE r.import_origin='mittab_bundle' OR EXISTS (
             SELECT 1 FROM core_importedroundmetadata_sources s
             JOIN core_tournamentimport i ON i.id=s.tournamentimport_id
             WHERE s.importedroundmetadata_id=m.id AND i.import_type='mittab_bundle'
         )
         ON CONFLICT (source_tournament_id, source_key) DO NOTHING",
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE core_importedroundjudge AS j SET judge_id=(
            SELECT d.id FROM core_judge d
            WHERE d.source_tournament_id=r.tournament_id AND d.source_key=('name:' || j.original_name)
         )
         FROM core_importedroundmetadata m JOIN core_round r ON r.id=m.round_id
         WHERE m.id=j.round_metadata_id AND (r.import_origin='mittab_bundle' OR EXISTS (
             SELECT 1 FROM core_importedroundmetadata_sources s
             JOIN core_tournamentimport i ON i.id=s.tournamentimport_id
             WHERE s.importedroundmetadata_id=m.id AND i.import_type='mittab_bundle'
         ))",
    )
    .execute(&mut *conn)
    .await?;

    let candidates = sqlx::query_scalar::<_, i64>(
        "SELECT DISTINCT CAST(d.id AS BIGINT)
         FROM core_debater d JOIN core_debateralias a ON a.debater_id=d.id
         JOIN core_importedroundjudge j ON j.debater_alias_id=a.id
         WHERE d.synthetic AND NOT d.temporary AND d.school_id IS NULL AND j.judge_id IS NOT NULL
         AND NOT EXISTS (
             SELECT 1 FROM core_syntheticresolutionlog log WHERE log.entity_type='debater'
             AND (log.synthetic_id=d.id OR log.resolved_to_id=d.id)
         )
         AND NOT EXISTS (
             SELECT 1 FROM core_debateralias a2 WHERE a2.debater_id=d.id AND (
               NOT EXISTS (SELECT 1 FROM core_importedroundjudge j2 WHERE j2.debater_alias_id=a2.id)
               OR EXISTS (SELECT 1 FROM core_importedroundjudge j2 WHERE j2.debater_alias_id=a2.id AND j2.judge_id IS NULL)
             )
         )",
    )
    .fetch_all(&mut *conn)
    .await?;
    for candidate in candidates {
        let plan = match delete_relations::plan(conn, "core_debater", candidate).await {
            Ok(plan) => plan,
            Err(DeleteError::Absent | DeleteError::Protected) => continue,
            Err(DeleteError::Database(error)) => return Err(error),
        };
        if plan.affected().all(|(table, _)| {
            matches!(
                table,
                "core_debater" | "core_debateralias" | "core_importedroundjudge"
            )
        }) {
            plan.apply(conn).await.map_err(|error| match error {
                DeleteError::Database(error) => error,
                _ => sqlx::Error::Protocol("Could not retire a migrated synthetic judge.".into()),
            })?;
        }
    }
    Ok(())
}
