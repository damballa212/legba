use super::*;
use sqlx::Row;

pub(crate) async fn invite(pool: &PgPool, platform: &str) -> AppResult<String> {
    let code = Uuid::new_v4().simple().to_string();
    sqlx::query("DELETE FROM quip_invitations WHERE expires_at<=now()")
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO quip_invitations(digest,platform) VALUES(sha256(convert_to($1,'UTF8')),$2)",
    )
    .bind(&code)
    .bind(platform)
    .execute(pool)
    .await?;
    Ok(code)
}

pub(crate) async fn set_mode(pool: &PgPool, public: bool) -> AppResult<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE quip_instance SET public_join=$1")
        .bind(public)
        .execute(&mut *tx)
        .await?;
    if !public {
        // Switching to private revokes public grants, not previously issued private grants.
        sqlx::query("DELETE FROM quip_links WHERE public_join")
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Local operator interface only. Never register these commands as bot messages.
pub async fn operator(pool: &PgPool, args: &[String]) -> AppResult<()> {
    let words = args.iter().map(String::as_str).collect::<Vec<_>>();
    match words.as_slice() {
        ["mode"] => {
            let public: bool = sqlx::query_scalar("SELECT public_join FROM quip_instance")
                .fetch_one(pool)
                .await?;
            println!("{}", if public { "public" } else { "private" });
        }
        ["mode", mode @ ("private" | "public")] => {
            set_mode(pool, *mode == "public").await?;
            println!("{mode}");
        }
        ["invite", platform @ ("discord" | "telegram")] => {
            println!("{}", invite(pool, platform).await?)
        }
        ["links"] => {
            for row in sqlx::query("SELECT scope,public_join FROM quip_links ORDER BY scope")
                .fetch_all(pool)
                .await?
            {
                println!(
                    "{}\t{}",
                    row.get::<String, _>("scope"),
                    if row.get::<bool, _>("public_join") {
                        "public"
                    } else {
                        "private"
                    }
                );
            }
        }
        ["unlink", scope] => {
            let count = sqlx::query("DELETE FROM quip_links WHERE scope=$1")
                .bind(scope)
                .execute(pool)
                .await?
                .rows_affected();
            if count == 0 {
                return Err(AppError::Validation("No matching link".into()));
            }
            println!("Unlinked");
        }
        _ => {
            return Err(AppError::Config(
                "Expected mode [public|private], invite telegram|discord, links or unlink SCOPE"
                    .into(),
            ));
        }
    }
    Ok(())
}
