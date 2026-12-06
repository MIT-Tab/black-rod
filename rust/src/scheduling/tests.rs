use super::*;

#[tokio::test]
async fn scheduler_persists_partial_uploads_in_either_order_and_rejects_stale_versions() {
    let schools = ",,,,,9/19-9/20\n,,,,# of Tournaments,1\nSchool Name,Region,Desired Tournaments,Priority,Tags,\nAlpha,North,1,1,,Rank 1\n";
    let dates = ",# of Tournaments,Tags\n9/19-9/20,1,\n";
    for schools_first in [true, false] {
        sqlx::any::install_default_drivers();
        let pool = sqlx::any::AnyPoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::migrations::migrate(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO core_user (id,username,password,email,first_name,last_name,date_joined,
                is_active,is_staff,is_superuser,can_view_private_videos)
                VALUES (1,'scheduler','fixture','','','',CURRENT_TIMESTAMP,TRUE,TRUE,TRUE,FALSE)",
        )
        .execute(&pool)
        .await
        .unwrap();
        let mut first = workspace(&pool).await.unwrap();
        if schools_first {
            first.schools_csv = schools.to_owned();
            first.schools_filename = "schools.csv".to_owned();
        } else {
            first.dates_csv = dates.to_owned();
            first.dates_filename = "dates.csv".to_owned();
        }
        assert!(first.summary().unwrap().is_none());
        assert!(update_files(&pool, &first, 1).await.unwrap());
        let mut pending = workspace(&pool).await.unwrap();
        assert_eq!(pending.version, first.version + 1);
        assert_eq!(pending.schools_filename, first.schools_filename);
        assert_eq!(pending.dates_filename, first.dates_filename);
        assert_eq!(pending.schools_csv, first.schools_csv);
        assert_eq!(pending.dates_csv, first.dates_csv);
        assert!(pending.summary().unwrap().is_none());

        pending.schools_csv = schools.to_owned();
        pending.schools_filename = "schools.csv".to_owned();
        pending.dates_csv = dates.to_owned();
        pending.dates_filename = "dates.csv".to_owned();
        assert!(update_files(&pool, &pending, 1).await.unwrap());
        assert!(!update_files(&pool, &first, 1).await.unwrap());
        let saved = workspace(&pool).await.unwrap();
        assert_eq!(saved.version, pending.version + 1);
        assert_eq!(
            (saved.schools_csv.as_str(), saved.dates_csv.as_str()),
            (schools, dates)
        );
        let validated = saved.summary().unwrap().unwrap();
        assert_eq!((validated.school_count, validated.date_count), (1, 1));
    }
}
