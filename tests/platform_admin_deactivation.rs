mod common;

use atom::{
    authz::repo::create_role_assignment,
    db::Database,
    error::AppError,
    identity::repo::{get_entity, update_entity},
    models::{
        entity::UpdateEntity,
        enums::{EntityStatus, SubjectKind},
        policy::CreateRoleAssignment,
    },
};
use uuid::Uuid;

async fn add_human(db: &Database) -> Uuid {
    let id = Uuid::new_v4();
    let sql = "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')";
    common::db::query(sql, sql)
        .bind(id)
        .bind(format!("platform-admin-deactivation-{id}"))
        .execute(db)
        .await
        .unwrap();
    id
}

fn deactivate() -> UpdateEntity {
    UpdateEntity {
        name: None,
        kind: None,
        alias: None,
        external_id: None,
        tenant_id: None,
        profile_id: None,
        profile_version_id: None,
        status: Some(EntityStatus::Inactive),
        attributes: None,
    }
}

#[tokio::test]
#[ignore]
async fn platform_admin_deactivation_preserves_one_active_administrator() {
    let db = common::pool().await;
    let admin = common::admin_id();
    let other = add_human(&db).await;

    let blocked = update_entity(&db, admin, deactivate()).await.unwrap_err();
    assert!(matches!(blocked, AppError::Conflict(_)));
    assert_eq!(
        get_entity(&db, admin).await.unwrap().status,
        EntityStatus::Active
    );

    let ordinary_deactivation = update_entity(&db, other, deactivate()).await.unwrap();
    assert_eq!(ordinary_deactivation.status, EntityStatus::Inactive);
    update_entity(
        &db,
        other,
        UpdateEntity {
            status: Some(EntityStatus::Active),
            ..deactivate()
        },
    )
    .await
    .unwrap();
    create_role_assignment(
        &db,
        CreateRoleAssignment {
            tenant_id: None,
            subject_kind: SubjectKind::Entity,
            subject_id: other,
            role_id: common::admin_role_id(),
        },
    )
    .await
    .unwrap();

    let (first, second) = tokio::join!(
        update_entity(&db, admin, deactivate()),
        update_entity(&db, other, deactivate()),
    );
    assert!(
        matches!(
            (&first, &second),
            (Ok(_), Err(AppError::Conflict(_))) | (Err(AppError::Conflict(_)), Ok(_))
        ),
        "{first:?}, {second:?}"
    );
    let first_status = get_entity(&db, admin).await.unwrap().status;
    let second_status = get_entity(&db, other).await.unwrap().status;
    assert_ne!(first_status, second_status);
}
