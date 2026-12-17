//! Écrans applicatifs `SunuStock`.

pub mod alerts;
pub mod change_password;
pub mod dashboard;
pub mod errors;
pub mod login;
pub mod movements;
pub mod pos;
pub mod products;
pub mod workspace;

pub use alerts::AlertsPage;
pub use change_password::ChangePasswordDialog;
pub use dashboard::DashboardPage;
pub use errors::{ForbiddenPage, NotFoundPage, ServerErrorPage};
pub use login::LoginPage;
pub use movements::MovementsPage;
pub use pos::PosPage;
pub use products::ProductsPage;
pub use workspace::WorkspaceRouteView;
