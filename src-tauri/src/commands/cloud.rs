//! AniNest 云服务账号（ADR 0012）：设置页登录，状态不过期。看、发云端弹幕，同步追番与进度都要登录

use crate::cloud::sync::{self, SyncStatus};
use crate::cloud::{self, AccountView, CloudStatus, CodePurpose};
use crate::core::AppResult;
use crate::core::host::Host;

pub async fn cloud_status(state: &Host) -> AppResult<CloudStatus> {
    Ok(cloud::status(state).await)
}

pub async fn finish_login_guide(state: &Host) -> AppResult<()> {
    cloud::finish_login_guide(state).await
}

pub async fn cloud_send_code(state: &Host, email: String, purpose: CodePurpose) -> AppResult<()> {
    cloud::send_code(state, &email, purpose).await
}

pub async fn cloud_register(state: &Host, email: String, password: String, display_name: String, code: String) -> AppResult<AccountView> {
    let user = cloud::register(state, &email, &password, &display_name, &code).await?;
    sync::kick();
    Ok(user)
}

pub async fn cloud_reset_password(state: &Host, email: String, code: String, password: String) -> AppResult<AccountView> {
    let user = cloud::reset_password(state, &email, &code, &password).await?;
    sync::kick();
    Ok(user)
}

pub async fn cloud_login(state: &Host, email: String, password: String) -> AppResult<AccountView> {
    let user = cloud::login(state, &email, &password).await?;
    sync::kick();
    Ok(user)
}

pub async fn cloud_logout(state: &Host) -> AppResult<()> {
    cloud::logout(state).await
}

pub async fn cloud_sync_status(state: &Host) -> AppResult<Option<SyncStatus>> {
    sync::status(state).await
}

pub async fn cloud_sync_now(state: &Host) -> AppResult<Option<SyncStatus>> {
    sync::sync_now(state).await
}

pub async fn set_cloud_sync(state: &Host, enabled: bool) -> AppResult<Option<SyncStatus>> {
    sync::set_enabled(state, enabled).await
}

pub async fn cloud_sync_adopt(state: &Host) -> AppResult<Option<SyncStatus>> {
    sync::adopt(state).await
}
