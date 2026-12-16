//! Écrans applicatifs `SunuStock`.

pub mod change_password;
pub mod dashboard;
pub mod errors;
pub mod login;
pub mod pos;
pub mod workspace;

pub use change_password::ChangePasswordDialog;
pub use dashboard::DashboardPage;
pub use errors::{ForbiddenPage, NotFoundPage, ServerErrorPage};
pub use login::LoginPage;
pub use pos::PosPage;
pub use workspace::WorkspaceRouteView;
