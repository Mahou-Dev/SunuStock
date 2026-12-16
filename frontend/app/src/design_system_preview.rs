//! Galerie interactive des tokens et composants de base (`frontend/ui`, Lot B1).
//!
//! Compilée uniquement lorsque la feature Cargo `design-system` est activée (Amendement FE3),
//! sans impact sur le budget WASM de production par défaut.

use crate::api::storage::{STORAGE_KEY_DENSITY, STORAGE_KEY_THEME, get_preference, set_preference};
use crate::layouts::use_browser_offline_state;
use crate::routes::{
    UserRole, nav_entries_for_role, resolve_warehouse_choices,
    should_prioritize_urgencies_on_mobile,
};
use crate::session::SessionManager;
use leptos::prelude::*;
use std::rc::Rc;
use sunustock_shared::WarehouseDto;
use sunustock_ui::{
    AlertBanner, AppShell, Badge, Button, ButtonVariant, ChartPoint, ChartSeries, Checkbox,
    ColumnAlign, ConfirmDialog, CursorPagination, DataTable, DeltaTrend, DensityMode, Dialog,
    DialogSize, Divider, Drawer, DrawerPlacement, EmptyIllustration, EmptyState, Icon, IconButton,
    IconKind, KpiCard, KpiDelta, KpiHierarchy, KpiValue, LineAreaChart, MAIN_CONTENT_ID,
    MoneyDisplay, NumberField, OfflineBanner, OfflineState, PasswordField, PasswordPurpose,
    RadioGroup, RadioOption, SearchField, Select, SelectOption, Size, Skeleton, SkeletonKind,
    SkipLink, SortDirection, SortState, StatusPill, SurfacePanel, Switch, TabItem, TabPanel,
    TableColumn, TableState, Tabs, TabsStyle, TextField, Textarea, ThemeMode, ToastAction,
    ToastOptions, ToastProvider, Tone, Tooltip, TooltipPlacement, UrgencyEmptyLine,
    format_quantity_millis, use_mobile_dock, use_toast,
};

/// Marqueur exclusif à la vitrine dev ; utilisé par la garde CI pour prouver son absence
/// du `.wasm` et du binaire API de production (Amendement B1-1).
pub const DESIGN_SYSTEM_BUILD_MARKER: &str = "SUNUSTOCK_DEV_ONLY_DESIGN_SYSTEM_MARKER_B1";

/// Détecte l'accès à `/design-system/shell` (aperçu dédié B2c).
#[must_use]
pub fn is_shell_preview_route() -> bool {
    #[cfg(target_arch = "wasm32")]
    if let Some(win) = web_sys::window() {
        let loc = win.location();
        if let Ok(path) = loc.pathname()
            && path.starts_with("/design-system/shell")
        {
            return true;
        }
        if let Ok(search) = loc.search()
            && search.contains("view=shell")
        {
            return true;
        }
    }
    false
}

/// Détecte l'accès à `/design-system` ou `?view=design-system`.
#[must_use]
pub fn is_design_system_route() -> bool {
    #[cfg(target_arch = "wasm32")]
    if let Some(win) = web_sys::window() {
        let loc = win.location();
        if let Ok(path) = loc.pathname()
            && path.starts_with("/design-system")
        {
            return true;
        }
        if let Ok(search) = loc.search()
            && search.contains("view=design-system")
        {
            return true;
        }
    }
    false
}

fn apply_initial_query_preferences() -> (ThemeMode, DensityMode) {
    #[cfg(target_arch = "wasm32")]
    if let Some(win) = web_sys::window()
        && let Ok(search) = win.location().search()
    {
        if search.contains("theme=dark") {
            let _ = set_preference(STORAGE_KEY_THEME, "dark");
        } else if search.contains("theme=light") {
            let _ = set_preference(STORAGE_KEY_THEME, "light");
        }
        if search.contains("density=compact") {
            let _ = set_preference(STORAGE_KEY_DENSITY, "compact");
        }
    }

    let theme = match get_preference(STORAGE_KEY_THEME).as_deref() {
        Some("dark") => ThemeMode::Dark,
        _ => ThemeMode::Light,
    };
    let density = match get_preference(STORAGE_KEY_DENSITY).as_deref() {
        Some("compact") => DensityMode::Compact,
        _ => DensityMode::Comfortable,
    };
    (theme, density)
}

#[component]
fn TokensAndMoneySection() -> impl IntoView {
    let qty = format_quantity_millis(12_000, "sacs");
    let qty_frac = format_quantity_millis(-2_500, "kg");
    let masked_cost: Option<i64> = None;

    view! {
        <SurfacePanel elevated=true aria_label="Tokens Casamance et montants FCFA">
            <h2 class="ds-section-title">"1. Tokens Casamance & Grand-Livre FCFA"</h2>
            <div class="ds-stack">
                <div class="ds-swatch-grid">
                    <div class="ds-swatch ds-swatch--primary"><span>"Primaire"</span><span>"Vert Mangrove"</span></div>
                    <div class="ds-swatch ds-swatch--accent"><span>"Accent"</span><span>"Ocre Latérite"</span></div>
                    <div class="ds-swatch ds-swatch--canvas"><span>"Fond toile"</span><span>"Papier chaud"</span></div>
                    <div class="ds-swatch ds-swatch--surface"><span>"Surface"</span><span>"Carte unifiée"</span></div>
                    <div class="ds-swatch ds-swatch--success"><span>"Succès"</span><span>"Validation"</span></div>
                    <div class="ds-swatch ds-swatch--warning"><span>"Attention"</span><span>"Seuil J-7"</span></div>
                    <div class="ds-swatch ds-swatch--danger"><span>"Critique"</span><span>"Rupture"</span></div>
                    <div class="ds-swatch ds-swatch--info"><span>"Information"</span><span>"Sync / Aide"</span></div>
                </div>
                <div class="ds-flex-row">
                    <MoneyDisplay centimes=Some(128_475_000_i64) class="ds-hero-money" />
                    <MoneyDisplay centimes=Some(-5_580_000_i64) />
                    <MoneyDisplay centimes=masked_cost />
                    <span class="ui-field-help tnum">{format!("Quantités : {qty} · {qty_frac}")}</span>
                </div>
            </div>
        </SurfacePanel>
    }
}

#[component]
fn ButtonsAndBadgesSection() -> impl IntoView {
    let (loading, set_loading) = signal(false);
    let (pressed, set_pressed) = signal(false);

    view! {
        <SurfacePanel aria_label="Boutons et badges">
            <h2 class="ds-section-title">"2. Boutons, icônes & badges sémantiques"</h2>
            <div class="ds-stack">
                <div class="ds-flex-row">
                    <Button variant=ButtonVariant::Primary on_click=Callback::new(move |_| set_loading.update(|v| *v = !*v))>
                        "Enregistrer"
                    </Button>
                    <Button variant=ButtonVariant::Accent size=Size::Lg>"Encaisser 14 311 FCFA"</Button>
                    <Button variant=ButtonVariant::Secondary>"Exporter"</Button>
                    <Button variant=ButtonVariant::Ghost>"Voir tout"</Button>
                    <Button variant=ButtonVariant::Danger>"Supprimer"</Button>
                    <Button variant=ButtonVariant::Primary loading=true>"Validation"</Button>
                    <span data-testid="ds-loading-wrap">
                        <Button variant=ButtonVariant::Secondary loading=loading on_click=Callback::new(move |_| set_loading.update(|v| *v = !*v))>"Tester"</Button>
                    </span>
                    <Button variant=ButtonVariant::Secondary disabled=true>"Désactivé"</Button>
                    <IconButton
                        icon=IconKind::Bell
                        aria_label="Alertes"
                        variant=ButtonVariant::Secondary
                        pressed=Signal::derive(move || Some(pressed.get()))
                        on_click=Callback::new(move |_| set_pressed.update(|v| *v = !*v))
                    />
                </div>
                <div class="ds-flex-row">
                    <Badge tone=Tone::Neutral>"Neutre"</Badge>
                    <Badge tone=Tone::Primary dot=true>"Boucotte"</Badge>
                    <Badge tone=Tone::Accent>"Wave enregistré"</Badge>
                    <StatusPill tone=Tone::Success label="Synchronisé" dot=true />
                    <StatusPill tone=Tone::Warning label="Expire dans 5 j" />
                    <StatusPill tone=Tone::Danger label="Rupture" dot=true />
                    <StatusPill tone=Tone::Info label="En cours" />
                </div>
            </div>
        </SurfacePanel>
    }
}

#[component]
fn FormsSection() -> impl IntoView {
    let (email, set_email) = signal(String::from("admin@sunustock.sn"));
    let (signin_pwd, set_signin_pwd) = signal(String::new());
    let (pwd, set_pwd) = signal(String::from("Boutique#26"));
    let (qty, set_qty) = signal(String::from("15 000"));
    let (search, set_search) = signal(String::new());
    let (note, set_note) = signal(String::new());
    let (wh, set_wh) = signal(String::from("esc"));

    let options = vec![
        SelectOption::new("all", "Tous les dépôts"),
        SelectOption::new("esc", "Boutique Escale"),
        SelectOption::new("bou", "Dépôt Boucotte"),
    ];

    view! {
        <SurfacePanel aria_label="Champs de formulaire">
            <h2 class="ds-section-title">"3. Champs, validation RFC 7807 & robustesse mot de passe"</h2>
            <div class="ds-grid-2">
                <div class="ds-stack">
                    <TextField
                        label="Adresse e-mail"
                        value=email
                        on_input=Callback::new(move |v| set_email.set(v))
                        input_type="email"
                        autocomplete="email"
                        help=Some("Compte actif Boutique Escale.".to_owned())
                    />
                    <TextField
                        label="Nom du produit (exemple en erreur)"
                        value=String::new()
                        on_input=Callback::new(|_| {})
                        placeholder="Ex. Ciment 32,5 R 50 kg"
                        error=Some("Champ requis : saisissez le nom du produit.".to_owned())
                    />
                    <PasswordField
                        label="Mot de passe de connexion (sans jauge)"
                        value=signin_pwd
                        on_input=Callback::new(move |v| set_signin_pwd.set(v))
                        purpose=PasswordPurpose::SignIn
                    />
                    <PasswordField
                        label="Nouveau mot de passe (création / changement)"
                        value=pwd
                        on_input=Callback::new(move |v| set_pwd.set(v))
                        purpose=PasswordPurpose::NewPassword
                        email_for_policy=Signal::derive(move || Some(email.get()))
                    />
                </div>
                <div class="ds-stack">
                    <NumberField
                        label="Somme remise"
                        value=qty
                        on_input=Callback::new(move |v| set_qty.set(v))
                        unit_suffix="FCFA"
                    />
                    <SearchField
                        label="Recherche catalogue"
                        value=search
                        on_input=Callback::new(move |v| set_search.set(v))
                        placeholder="Chercher un article ou code-barres..."
                    />
                    <Select
                        label="Dépôt actif"
                        options=options
                        value=wh
                        on_change=Callback::new(move |v| set_wh.set(v))
                    />
                    <Textarea
                        label="Motif d'ajustement"
                        value=note
                        on_input=Callback::new(move |v| set_note.set(v))
                        placeholder="Ex. Casse manutention constatée au déchargement..."
                    />
                </div>
            </div>
        </SurfacePanel>
    }
}

#[component]
fn ControlsAndTabsSection() -> impl IntoView {
    let (active_tab, set_active_tab) = signal(String::from("all"));
    let (seg_tab, set_seg_tab) = signal(String::from("sales"));
    let (sw_val, set_sw_val) = signal(true);
    let (chk_val, set_chk_val) = signal(false);
    let (pay_val, set_pay_val) = signal(String::from("cash"));

    let tabs = vec![
        TabItem::new("all", "Tout").with_count(5),
        TabItem::new("sales", "Ventes"),
        TabItem::new("receptions", "Réceptions"),
        TabItem::new("adj", "Ajustements").disabled(true),
    ];
    let seg_items = vec![
        TabItem::new("sales", "Chiffre d'affaires"),
        TabItem::new("qty", "Quantités"),
    ];
    let pay_opts = vec![
        RadioOption::new("cash", "Espèces").with_description("Calcul automatique de monnaie"),
        RadioOption::new("wave", "Wave").with_description("Enregistré sans appel passerelle"),
        RadioOption::new("orange_money", "Orange Money").with_description("Enregistré en caisse"),
    ];

    view! {
        <SurfacePanel aria_label="Onglets et contrôles tactiles">
            <h2 class="ds-section-title">"4. Onglets clavier & contrôles tactiles"</h2>
            <div class="ds-stack">
                <Tabs
                    items=tabs
                    active=active_tab
                    on_change=Callback::new(move |id| set_active_tab.set(id))
                    aria_label="Filtrer par opération"
                    id_prefix="ds-mov-tabs"
                />
                <TabPanel id_prefix="ds-mov-tabs" active=active_tab>
                    <p class="ui-field-help">
                        {move || match active_tab.get().as_str() {
                            "sales" => "Filtre actif : sorties de caisse comptoir.",
                            "receptions" => "Filtre actif : réceptions de bons de commande.",
                            _ => "Filtre actif : tous les mouvements du dépôt.",
                        }}
                    </p>
                </TabPanel>
                <Tabs
                    items=seg_items
                    active=seg_tab
                    on_change=Callback::new(move |id| set_seg_tab.set(id))
                    variant=TabsStyle::Segmented
                    aria_label="Métrique affichée"
                />
                <Divider />
                <Switch
                    label="Alertes critiques sur rupture"
                    checked=sw_val
                    on_toggle=Callback::new(move |v| set_sw_val.set(v))
                    hint=Some("Actif en JavaScript / clavier (Espace ou Entrée).".to_owned())
                />
                <Checkbox
                    label="Inclure les produits à stock nul"
                    checked=chk_val
                    on_change=Callback::new(move |v| set_chk_val.set(v))
                />
                <RadioGroup
                    label="Moyen de paiement comptoir (Option a)"
                    options=pay_opts
                    selected=pay_val
                    on_change=Callback::new(move |v| set_pay_val.set(v))
                    tactile=true
                />
            </div>
        </SurfacePanel>
    }
}

#[component]
fn FeedbackAndEmptySection() -> impl IntoView {
    let (show_offline, set_show_offline) = signal(true);

    view! {
        <SurfacePanel aria_label="Retours, squelettes et états vides">
            <h2 class="ds-section-title">"5. Alertes, ligne calme, squelettes & états vides SVG"</h2>
            <div class="ds-stack">
                <div class="ds-flex-row">
                    <Button variant=ButtonVariant::Secondary size=Size::Sm on_click=Callback::new(move |_| set_show_offline.update(|v| *v = !*v))>
                        "Basculer bandeau hors ligne"
                    </Button>
                </div>
                <OfflineBanner state=Signal::derive(move || {
                    if show_offline.get() {
                        OfflineState::Offline { pending_count: 2 }
                    } else {
                        OfflineState::Online
                    }
                }) />
                <AlertBanner
                    tone=Tone::Danger
                    title="Connexion refusée"
                    message="Adresse e-mail ou mot de passe incorrect. Vérifiez votre saisie ou adressez-vous au gérant."
                />
                <AlertBanner
                    tone=Tone::Success
                    message="Vente enregistrée · Wave (14 311 FCFA)"
                />
                <UrgencyEmptyLine />
                <Divider />
                <div class="ds-grid-2">
                    <Skeleton kind=SkeletonKind::Card />
                    <EmptyState
                        illustration=EmptyIllustration::SearchEmpty
                        title="Aucun article trouvé"
                        description="Aucun produit ne correspond à « ciment bleu » dans ce dépôt."
                        compact=true
                    >
                        <Button variant=ButtonVariant::Secondary size=Size::Sm>"Réinitialiser la recherche"</Button>
                    </EmptyState>
                </div>
            </div>
        </SurfacePanel>
    }
}

#[component]
fn OverlaysAndToastsSection() -> impl IntoView {
    let (dialog_open, set_dialog_open) = signal(false);
    let (confirm_open, set_confirm_open) = signal(false);
    let (drawer_open, set_drawer_open) = signal(false);
    let (dialog_note, set_dialog_note) = signal(String::from("Livraison prévue avant 17 h"));
    let (undo_status, set_undo_status) = signal(String::from("Aucune action annulée"));
    let toast = use_toast();

    let on_trigger_undo_toast = move |_| {
        if let Some(t) = toast {
            set_undo_status.set(String::from("Article retiré du ticket"));
            t.push(
                ToastOptions::new(Tone::Success, "Article retiré du ticket.")
                    .with_title("Caisse comptoir")
                    .with_duration_ms(1_800)
                    .with_action(ToastAction::new(
                        "Annuler",
                        Callback::new(move |()| {
                            set_undo_status.set(String::from("Retrait annulé"));
                        }),
                    )),
            );
        }
    };

    let on_trigger_error_toast = move |_| {
        if let Some(t) = toast {
            t.error(
                "Connexion serveur perdue",
                "La vente n'a pas été enregistrée. Vérifiez la connexion puis réessayez.",
            );
        }
    };

    view! {
        <SurfacePanel aria_label="Superpositions, notifications et infobulles">
            <h2 class="ds-section-title">"6. Superpositions, notifications & infobulles (Lot B2a)"</h2>
            <div class="ds-stack">
                <div class="ds-flex-row">
                    <span data-testid="b2a-open-dialog">
                        <Button
                            variant=ButtonVariant::Primary
                            on_click=Callback::new(move |_| set_dialog_open.set(true))
                        >
                            "Ouvrir le dialogue"
                        </Button>
                    </span>
                    <span data-testid="b2a-open-confirm">
                        <Button
                            variant=ButtonVariant::Danger
                            on_click=Callback::new(move |_| set_confirm_open.set(true))
                        >
                            "Confirmer annulation"
                        </Button>
                    </span>
                    <span data-testid="b2a-open-drawer">
                        <Button
                            variant=ButtonVariant::Secondary
                            on_click=Callback::new(move |_| set_drawer_open.set(true))
                        >
                            "Ouvrir le tiroir"
                        </Button>
                    </span>
                    <span data-testid="b2a-toast-undo">
                        <Button
                            variant=ButtonVariant::Secondary
                            on_click=Callback::new(on_trigger_undo_toast)
                        >
                            "Toast avec Annuler"
                        </Button>
                    </span>
                    <span data-testid="b2a-toast-error">
                        <Button
                            variant=ButtonVariant::Secondary
                            on_click=Callback::new(on_trigger_error_toast)
                        >
                            "Toast erreur persistante"
                        </Button>
                    </span>
                    <span data-testid="b2a-tooltip-wrap">
                        <Tooltip text="Raccourci : filtrer les alertes ouvertes" placement=TooltipPlacement::Top>
                            <IconButton
                                icon=IconKind::Info
                                aria_label="Aide sur le filtre des alertes"
                                variant=ButtonVariant::Secondary
                            />
                        </Tooltip>
                    </span>
                </div>
                <p class="ui-field-help" data-testid="b2a-undo-status">{move || undo_status.get()}</p>
            </div>

            <Dialog
                open=dialog_open
                on_close=Callback::new(move |()| set_dialog_open.set(false))
                title="Enregistrer une note de réception"
                description=Some("Les champs restent piégés au clavier jusqu'à la fermeture.".to_owned())
                size=DialogSize::Md
            >
                <div class="ds-stack">
                    <TextField
                        label="Observation livraison"
                        value=dialog_note
                        on_input=Callback::new(move |v| set_dialog_note.set(v))
                    />
                    <div class="ui-dialog-footer">
                        <Button
                            variant=ButtonVariant::Secondary
                            on_click=Callback::new(move |_| set_dialog_open.set(false))
                        >
                            "Fermer"
                        </Button>
                        <Button
                            variant=ButtonVariant::Primary
                            on_click=Callback::new(move |_| set_dialog_open.set(false))
                        >
                            "Valider la note"
                        </Button>
                    </div>
                </div>
            </Dialog>

            <ConfirmDialog
                open=confirm_open
                on_cancel=Callback::new(move |()| set_confirm_open.set(false))
                on_confirm=Callback::new(move |()| {
                    set_confirm_open.set(false);
                    if let Some(t) = toast {
                        t.info("Action confirmée.");
                    }
                })
                title="Annuler le bon BC-2026-0042 ?"
                message="Le bon repassera en état annulé et aucune réception ne sera possible."
                confirm_label="Annuler le bon"
                cancel_label="Conserver"
                confirm_variant=ButtonVariant::Danger
            />

            <Drawer
                open=drawer_open
                on_close=Callback::new(move |()| set_drawer_open.set(false))
                title="Alertes ouvertes — Boutique Escale"
                description=Some("2 alertes prioritaires sur le dépôt sélectionné.".to_owned())
                placement=DrawerPlacement::BottomSheetMobile
            >
                <div class="ds-stack">
                    <AlertBanner
                        tone=Tone::Danger
                        title="Rupture : Ciment 32,5 R 50 kg"
                        message="Stock nul à Boutique Escale. Réapprovisionnement conseillé."
                    />
                    <AlertBanner
                        tone=Tone::Warning
                        title="Échéance dans 5 jours : Colle PVC 500 ml"
                        message="Lot COL-2026-09 expire le 21/12/2026."
                    />
                    <Button
                        variant=ButtonVariant::Primary
                        on_click=Callback::new(move |_| set_drawer_open.set(false))
                    >
                        "Fermer le panneau"
                    </Button>
                </div>
            </Drawer>
        </SurfacePanel>
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DemoMovementRow {
    id: &'static str,
    product: &'static str,
    reference: &'static str,
    warehouse: &'static str,
    operation: &'static str,
    qty_millis: i64,
    unit: &'static str,
    amount_centimes: Option<i64>,
    time_label: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DemoTableView {
    Ready,
    Loading,
    Empty,
    Error,
}

fn demo_movement_rows() -> Vec<DemoMovementRow> {
    vec![
        DemoMovementRow {
            id: "m1",
            product: "Ciment 32,5 R 50 kg",
            reference: "Ticket VNT-2026-1084",
            warehouse: "Boutique Escale",
            operation: "Vente comptoir",
            qty_millis: -12_000,
            unit: "sacs",
            amount_centimes: Some(5_580_000),
            time_label: "14:42",
        },
        DemoMovementRow {
            id: "m2",
            product: "Fer à béton HA 12 mm (12 m)",
            reference: "Bon BC-2026-0041",
            warehouse: "Dépôt Boucotte",
            operation: "Réception fournisseur",
            qty_millis: 50_000,
            unit: "u",
            amount_centimes: Some(26_375_000),
            time_label: "13:18",
        },
        DemoMovementRow {
            id: "m3",
            product: "Peinture Vinylique Mat 15 L",
            reference: "Ticket VNT-2026-1083",
            warehouse: "Boutique Escale",
            operation: "Vente comptoir",
            qty_millis: -3_000,
            unit: "seaux",
            amount_centimes: Some(7_455_000),
            time_label: "12:55",
        },
        DemoMovementRow {
            id: "m4",
            product: "Couronne câble électrique 2,5 mm²",
            reference: "Ticket VNT-2026-1082",
            warehouse: "Dépôt Boucotte",
            operation: "Vente comptoir",
            qty_millis: -6_000,
            unit: "rlx",
            amount_centimes: Some(11_820_000),
            time_label: "11:37",
        },
        DemoMovementRow {
            id: "m5",
            product: "Carreau grès 60×60 beige (casse manutention)",
            reference: "Ajustement AJ-2026-0211",
            warehouse: "Dépôt Boucotte",
            operation: "Ajustement stock",
            qty_millis: -2_000,
            unit: "ctn",
            amount_centimes: None,
            time_label: "10:49",
        },
    ]
}

#[component]
fn DataAndChartsSection() -> impl IntoView {
    let (sort_state, set_sort_state) = signal(Some(SortState::new("time", SortDirection::Desc)));
    let (page_cursor, set_page_cursor) = signal(String::from("page_1"));
    let (table_view, set_table_view) = signal(DemoTableView::Ready);

    let primary_series = Signal::stored(ChartSeries::new(
        "Cette sem.",
        vec![
            ChartPoint::new("Mar 8", "Mardi 8 déc.", 86_400_000),
            ChartPoint::new("Mer 9", "Mercredi 9 déc.", 92_150_000),
            ChartPoint::new("Jeu 10", "Jeudi 10 déc.", 104_500_000),
            ChartPoint::new("Ven 11", "Vendredi 11 déc.", 112_800_000),
            ChartPoint::new("Sam 12", "Samedi 12 déc.", 141_280_000),
            ChartPoint::new("Dim 13", "Dimanche 13 déc.", 112_450_000),
            ChartPoint::new("Lun 14", "Lundi 14 déc.", 128_475_000),
        ],
    ));
    let comparison_series = Signal::stored(Some(ChartSeries::new(
        "Sem. préc.",
        vec![
            ChartPoint::new("Mar 8", "Mardi 1er déc.", 78_900_000),
            ChartPoint::new("Mer 9", "Mercredi 2 déc.", 85_200_000),
            ChartPoint::new("Jeu 10", "Jeudi 3 déc.", 82_100_000),
            ChartPoint::new("Ven 11", "Vendredi 4 déc.", 98_400_000),
            ChartPoint::new("Sam 12", "Samedi 5 déc.", 119_500_000),
            ChartPoint::new("Dim 13", "Dimanche 6 déc.", 101_000_000),
            ChartPoint::new("Lun 14", "Lundi 7 déc.", 102_300_000),
        ],
    )));

    let columns = vec![
        TableColumn::new("product", "Produit").mobile_priority(),
        TableColumn::new("warehouse", "Dépôt"),
        TableColumn::new("operation", "Opération"),
        TableColumn::new("qty", "Quantité").with_align(ColumnAlign::Right),
        TableColumn::new("amount", "Montant")
            .with_align(ColumnAlign::Right)
            .sortable(),
        TableColumn::new("time", "Heure")
            .with_align(ColumnAlign::Right)
            .sortable(),
    ];

    let rows_static = demo_movement_rows();
    let table_state = Signal::derive(move || match table_view.get() {
        DemoTableView::Ready => TableState::Ready(rows_static.clone()),
        DemoTableView::Loading => TableState::Loading { expected_rows: 4 },
        DemoTableView::Empty => TableState::Empty {
            title: "Aucun mouvement trouvé".to_owned(),
            description: "Modifiez le filtre de dépôt ou de période pour afficher l'historique."
                .to_owned(),
            illustration: EmptyIllustration::SearchEmpty,
        },
        DemoTableView::Error => TableState::Error {
            title: "Chargement impossible".to_owned(),
            message: "Le serveur n'a pas répondu dans le délai imparti.".to_owned(),
            on_retry: Some(Callback::new(move |()| {
                set_table_view.set(DemoTableView::Ready);
            })),
        },
    });

    let pagination = Signal::derive(move || {
        let cur = page_cursor.get();
        let has_prev = cur != "page_1";
        let has_next = cur == "page_1";
        Some(CursorPagination {
            has_prev,
            has_next,
            prev_cursor: Some(String::from("page_1")),
            next_cursor: Some(String::from("cursor_2026_12_14_1049")),
            page_summary: Some(format!("5 derniers mouvements · curseur {cur}")),
        })
    });

    view! {
        <div data-testid="b2b-section">
            <SurfacePanel aria_label="Indicateurs et visualisation Lot B2b">
            <h2 class="ds-section-title">"7. Données & Visualisation : KpiCard, LineAreaChart & DataTable (Lot B2b)"</h2>
            <div class="ds-stack">
                <div class="ds-b2b-hero-split">
                    <div data-testid="b2b-kpi-hero">
                        <KpiCard
                            label="Ventes du jour"
                            hierarchy=KpiHierarchy::Hero
                            value=Signal::stored(KpiValue::Money(Some(128_475_000)))
                            delta=Signal::stored(Some(KpiDelta::new(
                                1420,
                                "vs dimanche · 19 encaissements comptoir",
                                DeltaTrend::Up,
                                Some(true),
                            )))
                        />
                    </div>
                    <Divider vertical=true />
                    <div class="ds-b2b-submetrics">
                        <KpiCard
                            label="Valeur du stock disponible"
                            hierarchy=KpiHierarchy::Standard
                            value=Signal::stored(KpiValue::Money(Some(4_861_230_000)))
                            subtitle=Signal::stored(Some("2 dépôts · 1 rupture, 3 stocks bas".to_owned()))
                        />
                        <KpiCard
                            label="Marge estimée sur 30 jours"
                            hierarchy=KpiHierarchy::Standard
                            value=Signal::stored(KpiValue::PercentBps(2340))
                            subtitle=Signal::stored(Some("Réservée Admin / Gestionnaire".to_owned()))
                        />
                    </div>
                </div>

                <div data-testid="b2b-kpi-masked">
                    <KpiCard
                        label="Coût CUMP masqué (Vendeur)"
                        hierarchy=KpiHierarchy::Compact
                        value=Signal::stored(KpiValue::Money(None))
                    />
                </div>

                <Divider />

                <div data-testid="b2b-chart-wrap">
                    <LineAreaChart
                        title="Les ventes gagnent +14,2 % cette semaine, pic samedi à 1 412 800 FCFA"
                        primary=primary_series
                        comparison=comparison_series
                    />
                </div>

                <Divider />

                <div class="ds-flex-row">
                    <Button
                        variant=ButtonVariant::Secondary
                        size=Size::Sm
                        on_click=Callback::new(move |_| set_table_view.set(DemoTableView::Ready))
                    >
                        "État Prêt"
                    </Button>
                    <Button
                        variant=ButtonVariant::Secondary
                        size=Size::Sm
                        on_click=Callback::new(move |_| set_table_view.set(DemoTableView::Loading))
                    >
                        "État Chargement"
                    </Button>
                    <Button
                        variant=ButtonVariant::Secondary
                        size=Size::Sm
                        on_click=Callback::new(move |_| set_table_view.set(DemoTableView::Empty))
                    >
                        "État Vide"
                    </Button>
                    <span data-testid="b2b-table-state-error">
                        <Button
                            variant=ButtonVariant::Secondary
                            size=Size::Sm
                            on_click=Callback::new(move |_| set_table_view.set(DemoTableView::Error))
                        >
                            "État Erreur"
                        </Button>
                    </span>
                </div>

                <div class="ds-flex-row">
                    <span class="ui-field-help" data-testid="b2b-sort-state">
                        {move || match sort_state.get() {
                            Some(s) => format!("Tri API demandé : {}:{}", s.column_key, match s.direction {
                                SortDirection::Asc => "asc",
                                SortDirection::Desc => "desc",
                            }),
                            None => "Tri API : aucun".to_owned(),
                        }}
                    </span>
                    <span class="ui-field-help" data-testid="b2b-page-cursor">
                        {move || format!("Curseur actif : {}", page_cursor.get())}
                    </span>
                </div>

                <div data-testid="b2b-table-wrap">
                    <DataTable
                        caption="Cinq derniers mouvements de stock"
                        columns=columns
                        state=table_state
                        key_fn=|row: &DemoMovementRow| row.id.to_owned()
                        row_cells=|row: &DemoMovementRow| {
                            let qty_txt = format_quantity_millis(row.qty_millis, row.unit);
                            let amt = row.amount_centimes;
                            vec![
                                view! {
                                    <div>
                                        <strong>{row.product}</strong>
                                        <span class="ds-b2b-cell-sub">{row.reference}</span>
                                    </div>
                                }
                                .into_any(),
                                view! { <span>{row.warehouse}</span> }.into_any(),
                                view! { <span>{row.operation}</span> }.into_any(),
                                view! { <span class="tnum">{qty_txt}</span> }.into_any(),
                                view! {
                                    {if let Some(c) = amt {
                                        view! { <MoneyDisplay centimes=Signal::stored(Some(c)) /> }.into_any()
                                    } else {
                                        view! { <span class="ui-field-help">"Masqué"</span> }.into_any()
                                    }}
                                }
                                .into_any(),
                                view! { <span class="tnum">{row.time_label}</span> }.into_any(),
                            ]
                        }
                        sort=sort_state
                        on_sort=Callback::new(move |next| set_sort_state.set(Some(next)))
                        pagination=pagination
                        on_page=Callback::new(move |cursor| set_page_cursor.set(cursor))
                        sticky_header=true
                    />
                </div>
            </div>
        </SurfacePanel>
        </div>
    }
}

#[component]
fn DesignSystemShell() -> impl IntoView {
    let (initial_theme, initial_density) = apply_initial_query_preferences();
    let (theme, set_theme) = signal(initial_theme);
    let (density, set_density) = signal(initial_density);

    let toggle_theme = move |_| {
        let next = theme.get_untracked().toggled();
        if set_preference(STORAGE_KEY_THEME, next.as_data_attr()).is_ok() {
            set_theme.set(next);
        }
    };
    let toggle_density = move |_| {
        let next = match density.get_untracked() {
            DensityMode::Comfortable => DensityMode::Compact,
            DensityMode::Compact => DensityMode::Comfortable,
        };
        if set_preference(STORAGE_KEY_DENSITY, next.as_data_attr()).is_ok() {
            set_density.set(next);
        }
    };

    view! {
        <SkipLink />
        <main
            id=MAIN_CONTENT_ID
            tabindex="-1"
            class="ds-shell"
            data-app-shell-root="true"
            data-app-mounted="true"
            data-design-system="lot-b1"
            data-ds-marker=DESIGN_SYSTEM_BUILD_MARKER
        >
            <header class="ds-header">
                <div>
                    <h1 class="ds-title">"SunuStock — Design System (Lots B1, B2a & B2b)"</h1>
                    <p class="ds-subtitle">"Tokens Casamance, typographie Grand-Livre FCFA et composants accessibles"</p>
                </div>
                <div class="ds-toolbar">
                    <Button variant=ButtonVariant::Secondary size=Size::Sm on_click=Callback::new(toggle_density)>
                        {move || format!("Densité : {}", density.get().label_fr())}
                    </Button>
                    <Button variant=ButtonVariant::Primary size=Size::Sm on_click=Callback::new(toggle_theme)>
                        <Icon
                            kind=if theme.get_untracked() == ThemeMode::Dark { IconKind::Sun } else { IconKind::Moon }
                            size=Size::Sm
                        />
                        <span>{move || format!("Thème : {}", theme.get().label_fr())}</span>
                    </Button>
                </div>
            </header>

            <TokensAndMoneySection />
            <ButtonsAndBadgesSection />
            <FormsSection />
            <ControlsAndTabsSection />
            <FeedbackAndEmptySection />
            <OverlaysAndToastsSection />
            <DataAndChartsSection />
        </main>
    }
}

fn preview_warehouses(unassigned: bool) -> Vec<WarehouseDto> {
    if unassigned {
        return Vec::new();
    }
    let json = r#"[
        {
            "id": "01930000-0000-7000-8100-000000000001",
            "code": "DEP-ESC-01",
            "name": "Boutique Escale",
            "warehouse_type": "main_store",
            "address": "Rue du Commerce, Ziguinchor",
            "is_active": true
        },
        {
            "id": "01930000-0000-7000-8100-000000000002",
            "code": "DEP-BOU-02",
            "name": "Dépôt Boucotte",
            "warehouse_type": "warehouse",
            "address": "Boulevard des 50 m, Ziguinchor",
            "is_active": true
        }
    ]"#;
    serde_json::from_str(json).unwrap_or_default()
}

#[component]
fn ShellControlsHeader(
    role: ReadSignal<UserRole>,
    set_role: WriteSignal<UserRole>,
    unassigned_wh: ReadSignal<bool>,
    set_unassigned_wh: WriteSignal<bool>,
    cleanup_count: ReadSignal<u32>,
    active_warehouse: ReadSignal<String>,
    dock_hidden: ReadSignal<bool>,
    on_toggle_dock: Callback<()>,
) -> impl IntoView {
    view! {
        <div class="ds-header">
            <div>
                <h1 class="ds-title">"Activité du jour"</h1>
                <p class="ds-subtitle" data-testid="b2c-active-wh-label">
                    {move || format!(
                        "Lundi 14 déc. · Ziguinchor · Dépôt : {} · Rôle : {}",
                        active_warehouse.get(),
                        role.get().label_fr()
                    )}
                </p>
            </div>
            <div class="ds-toolbar">
                <span data-testid="b2c-role-admin">
                    <Button variant=ButtonVariant::Secondary size=Size::Sm on_click=Callback::new(move |_| set_role.set(UserRole::Admin))>
                        "Admin"
                    </Button>
                </span>
                <span data-testid="b2c-role-manager">
                    <Button variant=ButtonVariant::Secondary size=Size::Sm on_click=Callback::new(move |_| set_role.set(UserRole::StockManager))>
                        "Gestionnaire"
                    </Button>
                </span>
                <span data-testid="b2c-role-seller">
                    <Button variant=ButtonVariant::Secondary size=Size::Sm on_click=Callback::new(move |_| set_role.set(UserRole::Seller))>
                        "Vendeur"
                    </Button>
                </span>
                <span data-testid="b2c-toggle-unassigned">
                    <Button variant=ButtonVariant::Secondary size=Size::Sm on_click=Callback::new(move |_| set_unassigned_wh.update(|v| *v = !*v))>
                        {move || if unassigned_wh.get() { "Restaurer dépôts" } else { "Simuler 0 dépôt" }}
                    </Button>
                </span>
                <span data-testid="b2c-toggle-dock">
                    <Button variant=ButtonVariant::Secondary size=Size::Sm on_click=Callback::new(move |_| on_toggle_dock.run(()))>
                        {move || if dock_hidden.get() { "Afficher dock" } else { "Masquer dock" }}
                    </Button>
                </span>
                <span class="ui-field-help tnum" data-testid="b2c-cleanup-count">
                    {move || cleanup_count.get()}
                </span>
            </div>
        </div>
    }
}

#[component]
fn ShellDashboardPreviewContent(
    role: ReadSignal<UserRole>,
    set_role: WriteSignal<UserRole>,
    unassigned_wh: ReadSignal<bool>,
    set_unassigned_wh: WriteSignal<bool>,
    cleanup_count: ReadSignal<u32>,
    active_warehouse: ReadSignal<String>,
) -> impl IntoView {
    let mobile_dock = use_mobile_dock();
    let (dock_hidden, set_dock_hidden) = signal(false);

    let toggle_dock = Callback::new(move |()| {
        let next = !dock_hidden.get_untracked();
        set_dock_hidden.set(next);
        if let Some(ctx) = mobile_dock {
            ctx.set_hidden(next);
        }
    });

    let primary_series = Signal::stored(ChartSeries::new(
        "Cette sem.",
        vec![
            ChartPoint::new("Mar 8", "Mardi 8 déc.", 86_400_000),
            ChartPoint::new("Mer 9", "Mercredi 9 déc.", 92_150_000),
            ChartPoint::new("Jeu 10", "Jeudi 10 déc.", 104_500_000),
            ChartPoint::new("Ven 11", "Vendredi 11 déc.", 112_800_000),
            ChartPoint::new("Sam 12", "Samedi 12 déc.", 141_280_000),
            ChartPoint::new("Dim 13", "Dimanche 13 déc.", 112_450_000),
            ChartPoint::new("Lun 14", "Lundi 14 déc.", 128_475_000),
        ],
    ));

    view! {
        <div class="ds-stack" data-testid="b2c-shell-content" data-ds-marker=DESIGN_SYSTEM_BUILD_MARKER>
            <ShellControlsHeader
                role=role
                set_role=set_role
                unassigned_wh=unassigned_wh
                set_unassigned_wh=set_unassigned_wh
                cleanup_count=cleanup_count
                active_warehouse=active_warehouse
                dock_hidden=dock_hidden
                on_toggle_dock=toggle_dock
            />

            <SurfacePanel aria_label="Chiffres clés et urgences du jour">
                <div
                    class="ui-dashboard-hero-grid"
                    data-testid="b2c-hero-grid"
                    data-priority-urgencies-mobile=move || {
                        if should_prioritize_urgencies_on_mobile(role.get()) {
                            "true"
                        } else {
                            "false"
                        }
                    }
                >
                    <div class="ds-stack" data-testid="b2c-hero-sales-block">
                        <KpiCard
                            label="Ventes du jour"
                            hierarchy=KpiHierarchy::Hero
                            value=Signal::stored(KpiValue::Money(Some(128_475_000)))
                            delta=Signal::stored(Some(KpiDelta::new(
                                1420,
                                "vs dimanche · 19 encaissements comptoir",
                                DeltaTrend::Up,
                                Some(true),
                            )))
                        />
                        <Divider />
                        <div class="ds-b2b-submetrics">
                            <KpiCard
                                label="Valeur du stock disponible"
                                hierarchy=KpiHierarchy::Standard
                                value=Signal::derive(move || {
                                    if role.get() == UserRole::Seller {
                                        KpiValue::Money(None)
                                    } else {
                                        KpiValue::Money(Some(4_861_230_000))
                                    }
                                })
                            />
                            <KpiCard
                                label="Marge estimée sur 30 jours"
                                hierarchy=KpiHierarchy::Standard
                                value=Signal::derive(move || {
                                    if role.get() == UserRole::Seller {
                                        KpiValue::Money(None)
                                    } else {
                                        KpiValue::PercentBps(2340)
                                    }
                                })
                            />
                        </div>
                    </div>

                    <div class="ds-stack ui-dashboard-urgencies-col" data-testid="b2c-urgencies-block">
                        <h2 class="ds-section-title">"À traiter maintenant"</h2>
                        <AlertBanner
                            tone=Tone::Danger
                            title="Rupture : Ciment 32,5 R 50 kg"
                            message="Dépôt Boucotte · Stock nul (seuil 15 sacs)."
                        />
                        <AlertBanner
                            tone=Tone::Warning
                            title="Échéance dans 5 jours : Colle PVC 500 ml"
                            message="Boutique Escale · Lot 26-A (exp. 19 déc.)."
                        />
                    </div>
                </div>
            </SurfacePanel>

            <SurfacePanel aria_label="Courbe des ventes">
                <LineAreaChart
                    title="Les ventes gagnent +14,2 % cette semaine, pic samedi à 1 412 800 FCFA"
                    primary=primary_series
                />
            </SurfacePanel>
        </div>
    }
}

#[component]
fn ShellPreviewPage() -> impl IntoView {
    let (initial_theme, _) = apply_initial_query_preferences();
    let (theme, set_theme) = signal(initial_theme);
    let (role, set_role) = signal(UserRole::Admin);
    let (active_route, set_active_route) = signal(String::from("/"));
    let (unassigned_wh, set_unassigned_wh) = signal(false);
    let (active_warehouse, set_active_warehouse) = signal(String::from("all"));
    let (cleanup_count, set_cleanup_count) = signal(0_u32);
    let (offline_state, _set_offline_state) = use_browser_offline_state();
    let toast = use_toast();

    let session_mgr = StoredValue::new_local(SessionManager::new());
    session_mgr.with_value(|mgr| {
        mgr.register_logout_cleanup(Rc::new(move || {
            set_cleanup_count.update(|n| *n = n.saturating_add(1));
            set_active_warehouse.set(String::from("all"));
        }));
    });

    let nav_items = Signal::derive(move || nav_entries_for_role(role.get(), 2));
    let warehouses = Signal::derive(move || {
        resolve_warehouse_choices(role.get(), &preview_warehouses(unassigned_wh.get()))
    });

    let toggle_theme = Callback::new(move |()| {
        let next = theme.get_untracked().toggled();
        if set_preference(STORAGE_KEY_THEME, next.as_data_attr()).is_ok() {
            set_theme.set(next);
        }
    });

    let on_logout = Callback::new(move |()| {
        let mgr = session_mgr.get_value();
        crate::spawn_client_task(async move {
            mgr.logout().await;
            if let Some(t) = toast {
                t.info("Session et caches hors ligne purgés.");
            }
        });
    });

    view! {
        <AppShell
            nav_items=nav_items
            active_route=active_route
            on_navigate=Callback::new(move |href| set_active_route.set(href))
            warehouses=warehouses
            active_warehouse=active_warehouse
            on_warehouse_change=Callback::new(move |wh| set_active_warehouse.set(wh))
            unread_alerts=Signal::stored(2_u32)
            on_open_alerts=Callback::new(move |()| set_active_route.set(String::from("/alerts")))
            user_display_name=Signal::stored(String::from("Mamadou Diatta"))
            user_role_label=Signal::derive(move || role.get().label_fr().to_owned())
            theme=theme
            on_toggle_theme=toggle_theme
            offline_state=offline_state
            on_logout=on_logout
        >
            <ShellDashboardPreviewContent
                role=role
                set_role=set_role
                unassigned_wh=unassigned_wh
                set_unassigned_wh=set_unassigned_wh
                cleanup_count=cleanup_count
                active_warehouse=active_warehouse
            />
        </AppShell>
    }
}

/// Page de vitrine `/design-system` destinée à la revue visuelle et à la checklist DA.
#[component]
pub fn DesignSystemPage() -> impl IntoView {
    let show_shell = is_shell_preview_route();
    view! {
        <ToastProvider>
            {if show_shell {
                view! { <ShellPreviewPage /> }.into_any()
            } else {
                view! { <DesignSystemShell /> }.into_any()
            }}
        </ToastProvider>
    }
}
