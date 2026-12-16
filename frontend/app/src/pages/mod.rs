//! Écrans du socle applicatif `SunuStock` (Lot C).

pub mod change_password;
pub mod errors;
pub mod login;
pub mod workspace;

pub use change_password::ChangePasswordDialog;
pub use errors::{ForbiddenPage, NotFoundPage, ServerErrorPage};
pub use login::LoginPage;
pub use workspace::WorkspaceRouteView;
