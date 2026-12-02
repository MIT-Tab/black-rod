use sqlx::any::{AnyPoolOptions, install_default_drivers};

use super::team;

#[tokio::test]
async fn team_lookup_creates_names_and_reuses_the_same_roster_in_either_order() {
    install_default_drivers();
    let pool = AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::migrations::migrate(&pool).await.unwrap();
    let mut conn = pool.acquire().await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO core_school (id,name,short_name,included_in_oty,temporary,synthetic)
         VALUES (1,'Team School','',TRUE,FALSE,FALSE);
         INSERT INTO core_debater (id,first_name,last_name,status,school_id,
             dino_judge_contact_opt_in,dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
         VALUES (1,'Dana','Smith',1,1,FALSE,FALSE,'[]',FALSE,'',FALSE),
                (2,'Rory','Nguyen',1,1,FALSE,FALSE,'[]',FALSE,'',FALSE),
                (3,'Unaffiliated','Partner',1,NULL,FALSE,FALSE,'[]',FALSE,'',FALSE);",
    )
    .execute(&mut *conn)
    .await
    .unwrap();

    let affiliated = team(&mut conn, &[1, 2]).await.unwrap();
    assert_eq!(team(&mut conn, &[2, 1]).await.unwrap(), affiliated);
    let hybrid = team(&mut conn, &[1, 3]).await.unwrap();
    assert_ne!(hybrid, affiliated);
    let names = sqlx::query_as::<_, (i64, String)>(
        "SELECT CAST(id AS BIGINT),name FROM core_team ORDER BY id",
    )
    .fetch_all(&mut *conn)
    .await
    .unwrap();
    assert_eq!(
        names,
        [
            (affiliated, "Team School SN".to_owned()),
            (hybrid, "Team School / Unaffiliated SP".to_owned()),
        ]
    );
    let members = sqlx::query_as::<_, (i64, i64)>(
        "SELECT CAST(team_id AS BIGINT),CAST(debater_id AS BIGINT) FROM core_team_debaters ORDER BY team_id,debater_id",
    )
    .fetch_all(&mut *conn)
    .await
    .unwrap();
    assert_eq!(
        members,
        [(affiliated, 1), (affiliated, 2), (hybrid, 1), (hybrid, 3)]
    );
}
