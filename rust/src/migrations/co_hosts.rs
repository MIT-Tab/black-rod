use sqlx::AnyConnection;

/// Tournaments that schools ran together before co-hosts were stored, with the schools that
/// each one was missing. Most are from the online seasons and kept only one of their hosts.
const CO_HOSTED: &[(&str, &[&str])] = &[
    ("Smith/Amherst", &["Amherst"]),
    (
        "Binghamton / Bates (APDA Meeting) (Online No Points)",
        &["Bates"],
    ),
    (
        "W&M / UMass Amherst (Online No Points)",
        &["University of Massachusetts"],
    ),
    ("UMD / CUNY (Online No Points)", &["CUNY"]),
    (
        "GW / BU / Swat Novice (Online No Points)",
        &["George Washington", "Boston University"],
    ),
    ("Brown / Wesleyan (Online No Points)", &["Wesleyan"]),
    (
        "Harvard / Pitt (Online No Points)",
        &["University of Pittsburgh"],
    ),
    (
        "Columbia / Loyola (APDA Meeting) (Online No Points)",
        &["Loyola University Chicago"],
    ),
    ("Penn / Tufts (Online No Points)", &["Tufts"]),
    ("Hopkins / MIT (Online No Points)", &["MIT"]),
    ("AU / NU ProAms (Online No Points)", &["Northeastern"]),
    (
        "Fordham / Brandeis / Villanova (APDA Meeting) (Online No Points)",
        &["Brandeis", "Villanova"],
    ),
    (
        "UVA / Wellesley (Gender Minority) (Online No Points)",
        &["Wellesley"],
    ),
    ("Smith / Berkeley (Online No Points)", &["Berkeley"]),
    ("Chicago / Northwestern (Online)", &["Northwestern"]),
    ("Villanova II / Amherst (Online)", &["Amherst"]),
    ("Rutgers / Yale (Online)", &["Yale"]),
    (
        "NYU / WashU (Online)",
        &["Washington University in St. Louis"],
    ),
    ("BU / UMD (Online Proams)", &["Maryland"]),
    ("Williams / GU (Online)", &["Georgetown"]),
    (
        "Stanford / CUNY / W&M (Online)",
        &["CUNY", "William and Mary"],
    ),
    (
        "Brandeis / F&M / Berkeley (Online)",
        &["Franklin and Marshall", "Berkeley"],
    ),
    (
        "Swarthmore II / AU II / Moody Bible (Online)",
        &["American", "Moody Bible Institute"],
    ),
    (
        "Brown II / West Point / BC (Online)",
        &["West Point", "Boston College"],
    ),
    (
        "Princeton / NU II / Bates (Online)",
        &["Northeastern", "Bates"],
    ),
    (
        "Temple / Dartmouth / Wesleyan (Online)",
        &["Dartmouth", "Wesleyan"],
    ),
    (
        "Wellesley / TCNJ (Online) (Gender Minority)",
        &["The College of New Jersey"],
    ),
    ("UVA / Johns Hopkins Nationals (Online)", &["Johns Hopkins"]),
    ("Harvard / Penn (Online)", &["Penn"]),
    ("Columbia / Smith (Online)", &["Smith"]),
    ("NU / BC BIPOC (Online)", &["Boston College"]),
    ("Hopkins / AU (Online)", &["American"]),
    ("Tufts / UMD (Online)", &["Maryland"]),
    ("Fordham / GW ProAms (Online)", &["George Washington"]),
    ("Wesleyan / Temple (Online)", &["Temple"]),
    ("Pitt/CMU (Online)", &["Carnegie Mellon"]),
    ("WashU/Villanova (Online)", &["Villanova"]),
    ("Princeton/UMass (Online)", &["University of Massachusetts"]),
    ("Brown/Wesleyan", &["Wesleyan"]),
];

pub(super) async fn backfill(conn: &mut AnyConnection) -> Result<(), sqlx::Error> {
    // This one was stored under a made-up school named after both hosts. Smith becomes its main
    // host, and the manual name keeps later saves from retitling it "Smith".
    sqlx::query(
        "UPDATE core_tournament SET manual_name=name,
             host_id=(SELECT id FROM core_school WHERE name='Smith')
         WHERE name='Smith/Amherst'
           AND host_id=(SELECT id FROM core_school WHERE name='Smith/Amherst')
           AND EXISTS (SELECT 1 FROM core_school WHERE name='Smith')",
    )
    .execute(&mut *conn)
    .await?;
    for (tournament, schools) in CO_HOSTED {
        for school in *schools {
            sqlx::query(
                "INSERT INTO core_tournament_co_hosts (tournament_id,school_id)
                 SELECT t.id,s.id FROM core_tournament t JOIN core_school s ON s.name=$2
                 WHERE t.name=$1 AND t.host_id<>s.id AND NOT s.synthetic AND NOT s.temporary",
            )
            .bind(*tournament)
            .bind(*school)
            .execute(&mut *conn)
            .await?;
        }
    }
    if conn.backend_name() == "PostgreSQL" {
        // Later migrations share this transaction, and PostgreSQL cannot alter a table while
        // deferred checks on it are still waiting.
        sqlx::raw_sql("SET CONSTRAINTS ALL IMMEDIATE; SET CONSTRAINTS ALL DEFERRED")
            .execute(conn)
            .await?;
    }
    Ok(())
}
