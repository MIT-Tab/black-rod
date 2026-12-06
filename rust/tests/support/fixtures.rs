use sqlx::AnyPool;

pub async fn school(pool: &AnyPool, name: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO core_school (name, short_name, included_in_oty, temporary, synthetic)
         VALUES ($1,'',TRUE,FALSE,FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

pub async fn profile(pool: &AnyPool, name: &str, school: i64, season: Option<&str>) -> i64 {
    let (first, last) = name.split_once(' ').unwrap();
    sqlx::query_scalar(
        "INSERT INTO core_debater (first_name,last_name,status,school_id,first_season,latest_season,
          dino_judge_contact_opt_in,dino_to_contact_opt_in,region,temporary,elo_manual_opt,synthetic)
         VALUES ($1,$2,1,$3,$4,$4,FALSE,FALSE,'[]',FALSE,'',FALSE) RETURNING CAST(id AS BIGINT)",
    )
    .bind(first)
    .bind(last)
    .bind(school)
    .bind(season)
    .fetch_one(pool)
    .await
    .unwrap()
}

pub async fn tournament(pool: &AnyPool, name: &str, host: i64) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO core_tournament (name,manual_name,short_name,host_id,date,season,num_rounds,
         num_teams,num_novice_teams,num_debaters,num_novice_debaters,qual,noty,soty,toty,
         qual_type,autoqual_bar,name_suffix,online_qual_points)
         VALUES ($1,$1,'',$2,'2025-10-12','2025',5,32,0,64,0,FALSE,FALSE,TRUE,TRUE,0,0,0,FALSE)
         RETURNING CAST(id AS BIGINT)",
    )
    .bind(name)
    .bind(host)
    .fetch_one(pool)
    .await
    .unwrap()
}
