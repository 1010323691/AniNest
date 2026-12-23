//! AniNest 云服务账号（ADR 0012）：设置页登录，状态不过期；目前只有发弹幕需要登录

use crate::cloud::{self, AccountView, CloudStatus, CodePurpose};
use crate::core::AppResult;
use crate::core::host::Host;

pub async fn cloud_status(state: &Host) -> AppResult<CloudStatus> {
    Ok(cloud::status(state).await)
}

pub async fn cloud_send_code(state: &Host, email: String, purpose: CodePurpose) -> AppResult<()> {
    cloud::send_code(state, &email, purpose).await
}

pub async fn cloud_register(state: &Host, email: String, password: String, display_name: String, code: String) -> AppResult<AccountView> {
    cloud::register(state, &email, &password, &display_name, &code).await
}

pub async fn cloud_reset_password(state: &Host, email: String, code: String, password: String) -> AppResult<AccountView> {
    cloud::reset_password(state, &email, &code, &password).await
}

pub async fn cloud_login(state: &Host, email: String, password: String) -> AppResult<AccountView> {
    cloud::login(state, &email, &password).await
}

pub async fn cloud_logout(state: &Host) -> AppResult<()> {
    cloud::logout(state).await
}
