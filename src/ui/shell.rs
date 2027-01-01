use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::href;
use topcoat::view::{Child, View, component, view};

use super::entries::home;
use super::login::logout;
use super::settings::settings;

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
async fn navigation(cx: &Cx, active: Nav) -> Result<impl View> {
    let entries = active == Nav::Entries;
    let settings_active = active == Nav::Settings;
    Ok(view! {
        <nav data-slot="navigation" aria-label="Primary">
            <div class="nav-group" data-slot="navigation-group">
                <p class="t-caps">"Knowledge"</p>
                <ul data-slot="navigation-list">
                    <li data-slot="navigation-item">
                        <a
                            href=(href!(home))
                            class="nav-item"
                            data-slot="navigation-link"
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
                            href=(href!(settings))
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
    #[default] wide: bool,
    #[default] child: Child<'_>,
) -> Result<impl View> {
    let section = match active {
        Nav::Entries => "Entries",
        Nav::Settings => "Settings",
    };
    let entries = active == Nav::Entries;
    let settings_active = active == Nav::Settings;
    let show_page = page_title != section;
    let page_class = if wide { "page" } else { "page page-narrow" };
    Ok(view! {
        <div
            class="app-shell"
            data-slot="app-shell"
            data-shell-layout="true"
            data-phone-drawer="true"
            data-phone-navigation="bottom"
        >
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
                        </div>
                        <div class="dialog-body" data-slot="dialog-body">
                            navigation(active: active)
                        </div>
                    </div>
                    <div class="app-shell-phone-brand">
                        brand_mark()
                    </div>
                    <nav class="app-shell-breadcrumb" data-slot="breadcrumb" aria-label="Breadcrumb">
                        <ol class="breadcrumb" data-slot="breadcrumb-list">
                            <li data-slot="breadcrumb-item">
                                <a href=(href!(home)) data-slot="breadcrumb-link">"Bunsho"</a>
                            </li>
                            <li class="sep" data-slot="breadcrumb-separator" aria-hidden="true">"/"</li>
                            if show_page {
                                <li data-slot="breadcrumb-item">
                                    if entries {
                                        <a href=(href!(home)) data-slot="breadcrumb-link">(section)</a>
                                    } else {
                                        <a href=(href!(settings)) data-slot="breadcrumb-link">(section)</a>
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
                        class="btn btn-ghost btn-sm btn-icon"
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
                            <a href=(href!(settings)) class="btn btn-ghost btn-sm">
                                icon_settings()
                                <span>"Settings"</span>
                            </a>
                            <form method="post" action=(href!(logout))>
                                <button type="submit" class="btn btn-ghost btn-sm">
                                    icon_sign_out()
                                    <span>"Sign out"</span>
                                </button>
                            </form>
                        </div>
                    </div>
                </header>
                <div class=(page_class)>
                    (child)
                </div>
            </main>
            <nav class="bottom-nav" data-slot="bottom-nav" aria-label="Primary">
                <ul class="bottom-nav-list">
                    <li data-slot="bottom-nav-item">
                        <a
                            href=(href!(home))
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
                            href=(href!(settings))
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
    })
}
