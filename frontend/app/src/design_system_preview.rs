//! Galerie interactive des tokens et composants de base (`frontend/ui`, Lot B1).
//!
//! Compilée uniquement lorsque la feature Cargo `design-system` est activée (Amendement FE3),
//! sans impact sur le budget WASM de production par défaut.

use crate::api::storage::{STORAGE_KEY_DENSITY, STORAGE_KEY_THEME, get_preference, set_preference};
use leptos::prelude::*;
use sunustock_ui::{
    AlertBanner, Badge, Button, ButtonVariant, Checkbox, DensityMode, Divider, EmptyIllustration,
    EmptyState, Icon, IconButton, IconKind, MAIN_CONTENT_ID, MoneyDisplay, NumberField,
    OfflineBanner, OfflineState, PasswordField, PasswordPurpose, RadioGroup, RadioOption,
    SearchField, Select, SelectOption, Size, Skeleton, SkeletonKind, SkipLink, StatusPill,
    SurfacePanel, Switch, TabItem, TabPanel, Tabs, TabsStyle, TextField, Textarea, ThemeMode, Tone,
    UrgencyEmptyLine, format_quantity_millis,
};

/// Marqueur exclusif à la vitrine dev ; utilisé par la garde CI pour prouver son absence
/// du `.wasm` et du binaire API de production (Amendement B1-1).
pub const DESIGN_SYSTEM_BUILD_MARKER: &str = "SUNUSTOCK_DEV_ONLY_DESIGN_SYSTEM_MARKER_B1";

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

/// Page de vitrine `/design-system` destinée à la revue visuelle et à la checklist DA.
#[component]
pub fn DesignSystemPage() -> impl IntoView {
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
            data-app-mounted="true"
            data-design-system="lot-b1"
            data-ds-marker=DESIGN_SYSTEM_BUILD_MARKER
        >
            <header class="ds-header">
                <div>
                    <h1 class="ds-title">"SunuStock — Design System (Lot B1)"</h1>
                    <p class="ds-subtitle">"Tokens Casamance, typographie Grand-Livre FCFA et composants de base accessibles"</p>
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
        </main>
    }
}
