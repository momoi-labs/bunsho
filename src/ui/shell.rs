use topcoat::Result;
use topcoat::context::Cx;
use topcoat::view::{Child, View, component, view};

use super::{document, home_href, logout_href, settings_href};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Nav {
    Entries,
    Settings,
}

#[component]
pub(super) async fn brand_mark(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <span class="brand-mark" aria-hidden="true">"文"</span>
    })
}

#[component]
pub(super) async fn brand_lockup(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <div class="brand">
            brand_mark()
            <div class="brand-copy">
                <span class="t-label">"Bunsho"</span>
                <span class="t-metadata muted">"Knowledge base"</span>
            </div>
        </div>
    })
}

#[component]
async fn icon_entries(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            <path d="M8 6h13"></path>
            <path d="M8 12h13"></path>
            <path d="M8 18h13"></path>
            <path d="M3 6h.01"></path>
            <path d="M3 12h.01"></path>
            <path d="M3 18h.01"></path>
        </svg>
    })
}

#[component]
async fn icon_settings(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            <path d="M20 7h-9"></path>
            <path d="M14 17H5"></path>
            <circle cx="17" cy="17" r="3"></circle>
            <circle cx="7" cy="7" r="3"></circle>
        </svg>
    })
}

#[component]
async fn icon_menu(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            <path d="M4 6h16"></path>
            <path d="M4 12h16"></path>
            <path d="M4 18h16"></path>
        </svg>
    })
}

#[component]
async fn icon_account(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            <circle cx="12" cy="12" r="10"></circle>
            <circle cx="12" cy="10" r="3"></circle>
            <path d="M7 20.662V19a2 2 0 0 1 2-2h6a2 2 0 0 1 2 2v1.662"></path>
        </svg>
    })
}

#[component]
async fn icon_sign_out(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            <path d="m16 17 5-5-5-5"></path>
            <path d="M21 12H9"></path>
            <path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"></path>
        </svg>
    })
}

#[component]
pub(super) async fn icon_close(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            <path d="M18 6 6 18"></path>
            <path d="m6 6 12 12"></path>
        </svg>
    })
}

#[component]
pub(super) async fn icon_restore(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            <path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"></path>
            <path d="M3 3v5h5"></path>
        </svg>
    })
}

#[component]
pub(super) async fn icon_compare(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            <circle cx="18" cy="18" r="3"></circle>
            <circle cx="6" cy="6" r="3"></circle>
            <path d="M13 6h3a2 2 0 0 1 2 2v7"></path>
            <path d="M11 18H8a2 2 0 0 1-2-2V9"></path>
        </svg>
    })
}

#[component]
pub(super) async fn icon_ban(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            <circle cx="12" cy="12" r="9"></circle>
            <path d="m4.9 4.9 14.2 14.2"></path>
        </svg>
    })
}

#[component]
pub(super) async fn icon_unlink(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            <path d="m18.84 12.25 1.72-1.71h-.02a5.004 5.004 0 0 0-.12-7.07 5.006 5.006 0 0 0-6.95 0l-1.72 1.71"></path>
            <path d="m5.17 11.75-1.71 1.71a5.004 5.004 0 0 0 .12 7.07 5.006 5.006 0 0 0 6.95 0l1.71-1.71"></path>
            <path d="M8 2v3"></path>
            <path d="M2 8h3"></path>
            <path d="M16 19v3"></path>
            <path d="M19 16h3"></path>
        </svg>
    })
}

#[component]
pub(super) async fn icon_pencil(cx: &Cx) -> Result<impl View> {
    let _ = cx;
    Ok(view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            <path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"></path>
            <path d="m15 5 4 4"></path>
        </svg>
    })
}

#[component]
pub(super) async fn confirm_dialog(
    cx: &Cx,
    id: &str,
    title: &str,
    action: &str,
    submit: &str,
    #[default] safe: bool,
    #[default] child: Child<'_>,
) -> Result<impl View> {
    let _ = cx;
    let title_id = format!("{id}-title");
    let button = if safe {
        "btn btn-primary btn-sm"
    } else {
        "btn btn-danger btn-sm"
    };
    Ok(view! {
        <div id=(id) popover="auto" class="dialog confirm-dialog" data-slot="dialog" role="dialog" aria-labelledby=(&title_id)>
            <form method="post" action=(action)>
                <div class="dialog-header" data-slot="dialog-header">
                    <h3 class="t-h3" id=(&title_id)>(title)</h3>
                </div>
                <div class="dialog-body" data-slot="dialog-body">
                    (child)
                </div>
                <div class="dialog-footer" data-slot="dialog-footer">
                    <button type="button" class="btn btn-ghost btn-sm" popovertarget=(id) popovertargetaction="hide">"Cancel"</button>
                    <button type="submit" class=(button)>(submit)</button>
                </div>
            </form>
        </div>
    })
}

#[component]
async fn navigation(cx: &Cx, active: Nav, #[default] in_drawer: bool) -> Result<impl View> {
    let home = home_href(cx);
    let settings = settings_href(cx);
    let entries = active == Nav::Entries;
    let settings_active = active == Nav::Settings;
    Ok(view! {
        <nav data-slot="navigation" aria-label="Primary">
            <div class="nav-group" data-slot="navigation-group">
                <p class="t-caps">"Knowledge"</p>
                <ul data-slot="navigation-list">
                    <li data-slot="navigation-item">
                        <a
                            href=(home.as_str())
                            class="nav-item"
                            data-slot="navigation-link"
                            autofocus=(in_drawer)
                            if entries { aria-current="page" }
                        >
                            icon_entries()
                            <span class="grow truncate">"Entries"</span>
                        </a>
                    </li>
                </ul>
            </div>
            <div class="nav-group" data-slot="navigation-group">
                <p class="t-caps">"Settings"</p>
                <ul data-slot="navigation-list">
                    <li data-slot="navigation-item">
                        <a
                            href=(settings.as_str())
                            class="nav-item"
                            data-slot="navigation-link"
                            if settings_active { aria-current="page" }
                        >
                            icon_settings()
                            <span class="grow truncate">"Settings"</span>
                        </a>
                    </li>
                </ul>
            </div>
        </nav>
    })
}

#[component]
pub(super) async fn console_shell(
    cx: &Cx,
    username: &str,
    active: Nav,
    page_title: &str,
    #[default] title: Option<&str>,
    #[default] child: Child<'_>,
) -> Result<impl View> {
    let section = match active {
        Nav::Entries => "Entries",
        Nav::Settings => "Settings",
    };
    let home = home_href(cx);
    let settings = settings_href(cx);
    let entries = active == Nav::Entries;
    let settings_active = active == Nav::Settings;
    let show_page = page_title != section;
    Ok(view! {
        document(title: title.unwrap_or(page_title),
        <div
            class="app-shell"
            data-slot="app-shell"
            data-shell-layout="true"
            data-phone-drawer="true"
            data-phone-navigation="bottom"
        >
            <a href="#main-content" class="skip-link">"Skip to content"</a>
            <aside class="sidebar" data-slot="sidebar">
                <div class="sidebar-header" data-slot="sidebar-header">
                    brand_lockup()
                </div>
                <div class="sidebar-body" data-slot="sidebar-body">
                    navigation(active: active)
                </div>
            </aside>
            <main class="grow" data-slot="app-shell-main">
                <header class="topbar" data-slot="header" data-variant="default">
                    <button
                        type="button"
                        class="btn btn-ghost btn-sm btn-icon app-shell-menu"
                        popovertarget="navigation-drawer"
                        aria-label="Open navigation"
                        title="Navigation"
                    >
                        icon_menu()
                    </button>
                    <div
                        id="navigation-drawer"
                        popover="auto"
                        class="dialog app-shell-drawer navigation-drawer"
                        data-slot="popover-content"
                        aria-label="Navigation"
                    >
                        <div class="dialog-header" data-slot="dialog-header">
                            brand_lockup()
                            <button
                                type="button"
                                class="btn btn-ghost btn-sm btn-icon drawer-close"
                                popovertarget="navigation-drawer"
                                popovertargetaction="hide"
                                aria-label="Close navigation"
                            >
                                icon_close()
                            </button>
                        </div>
                        <div class="dialog-body" data-slot="dialog-body">
                            navigation(active: active, in_drawer: true)
                        </div>
                    </div>
                    <div class="app-shell-phone-brand">
                        brand_mark()
                    </div>
                    <nav class="app-shell-breadcrumb" data-slot="breadcrumb" aria-label="Breadcrumb">
                        <ol class="breadcrumb" data-slot="breadcrumb-list">
                            <li data-slot="breadcrumb-item">
                                <a href=(home.as_str()) data-slot="breadcrumb-link">"Bunsho"</a>
                            </li>
                            <li class="sep" data-slot="breadcrumb-separator" aria-hidden="true">"/"</li>
                            if show_page {
                                <li data-slot="breadcrumb-item">
                                    if entries {
                                        <a href=(home.as_str()) data-slot="breadcrumb-link">(section)</a>
                                    } else {
                                        <a href=(settings.as_str()) data-slot="breadcrumb-link">(section)</a>
                                    }
                                </li>
                                <li class="sep" data-slot="breadcrumb-separator" aria-hidden="true">"/"</li>
                                <li data-slot="breadcrumb-item">
                                    <span class="truncate" data-slot="breadcrumb-page" aria-current="page">(page_title)</span>
                                </li>
                            } else {
                                <li data-slot="breadcrumb-item">
                                    <span data-slot="breadcrumb-page" aria-current="page">(section)</span>
                                </li>
                            }
                        </ol>
                    </nav>
                    <div class="grow"></div>
                    <button
                        type="button"
                        class="btn btn-ghost btn-sm btn-icon account-trigger"
                        popovertarget="account-menu"
                        aria-label="Account"
                        title="Account"
                    >
                        icon_account()
                    </button>
                    <div
                        id="account-menu"
                        popover="auto"
                        data-slot="popover-content"
                        class="account-popover"
                    >
                        <div class="app-shell-account">
                            <p class="app-shell-account-identity">
                                "Signed in as " (username)
                            </p>
                            <a href=(settings.as_str()) class="btn btn-ghost btn-sm">
                                icon_settings()
                                <span>"Settings"</span>
                            </a>
                            <hr class="separator">
                            <form method="post" action=(logout_href(cx))>
                                <button type="submit" class="btn btn-ghost btn-sm">
                                    icon_sign_out()
                                    <span>"Sign out"</span>
                                </button>
                            </form>
                        </div>
                    </div>
                </header>
                <div class="page" id="main-content" tabindex="-1">
                    (child)
                </div>
            </main>
            <nav class="bottom-nav" data-slot="bottom-nav" aria-label="Primary">
                <ul class="bottom-nav-list">
                    <li data-slot="bottom-nav-item">
                        <a
                            href=(home.as_str())
                            class="bottom-nav-link"
                            data-slot="bottom-nav-link"
                            if entries { aria-current="page" }
                        >
                            <span class="bottom-nav-icon" aria-hidden="true">
                                icon_entries()
                            </span>
                            <span>"Entries"</span>
                        </a>
                    </li>
                    <li data-slot="bottom-nav-item">
                        <a
                            href=(settings.as_str())
                            class="bottom-nav-link"
                            data-slot="bottom-nav-link"
                            if settings_active { aria-current="page" }
                        >
                            <span class="bottom-nav-icon" aria-hidden="true">
                                icon_settings()
                            </span>
                            <span>"Settings"</span>
                        </a>
                    </li>
                </ul>
            </nav>
        </div>
        )
    })
}
