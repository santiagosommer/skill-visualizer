use std::cell::{Cell, OnceCell, RefCell};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::process::{ChildStdin, Command, ExitStatus, Stdio};
use std::thread;
use std::time::Duration;

use block2::{DynBlock, RcBlock};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::Message;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSAlertStyle, NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate,
    NSApplicationTerminateReply, NSBackingStoreType, NSColor, NSEventModifierFlags, NSMenu,
    NSMenuItem, NSModalResponse, NSWindow, NSWindowDelegate, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{
    ns_string, NSError, NSHTTPURLResponse, NSNotification, NSObject, NSPoint, NSRect, NSSize,
    NSString, NSURLErrorCancelled, NSURLErrorDomain, NSURLRequest, NSUserDefaults, NSURL,
};
use objc2_web_kit::{
    WKContentWorld, WKFrameInfo, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKNavigationResponse, WKNavigationResponsePolicy, WKNavigationType,
    WKScriptMessage, WKScriptMessageHandlerWithReply, WKUIDelegate, WKUserContentController,
    WKWebView, WKWebViewConfiguration, WKWebsiteDataStore, WKWindowFeatures,
};

use crate::logic::{
    data_directory_override, decide_navigation, external_link, is_app_page, parse_handshake,
    response_allowed, Decision, Handshake, LinkAction, Target,
};

const NAME: &str = "Skill Visualizer";
const SERVER_NAME: &str = "skill-visualizer";
const STARTUP_SECONDS: u64 = 30;

#[derive(Clone, Copy, PartialEq, Eq)]
enum QuitState {
    Idle,
    CheckingDraft,
    StoppingServer,
}

type QuitReply = RcBlock<dyn Fn(*mut AnyObject, *mut NSString)>;

struct Ivars {
    quit_reply: RefCell<Option<QuitReply>>,
    quit_ticket: Cell<u64>,
    window: OnceCell<Retained<NSWindow>>,
    web_view: OnceCell<Retained<WKWebView>>,
    server_running: Cell<bool>,
    server_input: RefCell<Option<ChildStdin>>,
    startup_output: RefCell<Vec<u8>>,
    startup_token: Cell<u64>,
    app_url: RefCell<Option<String>>,
    page_available: Cell<bool>,
    failure_shown: Cell<bool>,
    quit_state: Cell<QuitState>,
}

thread_local! {
    static DELEGATE: RefCell<Option<Retained<Delegate>>> = const { RefCell::new(None) };
}

fn on_main(work: impl FnOnce(&Delegate) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        let delegate = DELEGATE.with(|slot| slot.borrow().clone());
        if let Some(delegate) = delegate {
            work(&delegate);
        }
    });
}

fn url_string(url: Option<Retained<NSURL>>) -> Option<String> {
    url?.absoluteString().map(|value| value.to_string())
}

fn request_url(request: &NSURLRequest) -> Option<String> {
    url_string(request.URL())
}

fn open_external(url: &str) {
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

fn exit_reason(status: ExitStatus) -> String {
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("exit status {code}"),
        (None, Some(signal)) => format!("signal {signal}"),
        _ => "an unknown status".to_owned(),
    }
}

fn link_action<'a>(
    action: &WKNavigationAction,
    source_url: &'a Option<String>,
    target_url: &'a Option<String>,
) -> LinkAction<'a> {
    let (link_activated, source_is_main_frame) = unsafe {
        (
            action.navigationType() == WKNavigationType::LinkActivated,
            action
                .sourceFrame()
                .map(|frame| frame.isMainFrame())
                .unwrap_or(false),
        )
    };
    LinkAction {
        link_activated,
        source_is_main_frame,
        source_url: source_url.as_deref(),
        target_url: target_url.as_deref(),
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SVDesktopApp"]
    #[ivars = Ivars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn application_did_finish_launching(&self, _notification: &NSNotification) {
            self.launch();
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn application_should_terminate(
            &self,
            _sender: &NSApplication,
        ) -> NSApplicationTerminateReply {
            self.should_terminate()
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn application_will_terminate(&self, _notification: &NSNotification) {
            self.close_server_input();
        }
    }

    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, _sender: &NSWindow) -> bool {
            NSApplication::sharedApplication(self.mtm()).terminate(None);
            false
        }
    }

    unsafe impl WKScriptMessageHandlerWithReply for Delegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:replyHandler:))]
        fn quit_message(
            &self,
            _controller: &WKUserContentController,
            message: &WKScriptMessage,
            reply: &DynBlock<dyn Fn(*mut AnyObject, *mut NSString)>,
        ) {
            let ivars = self.ivars();
            let body = unsafe { message.body() };
            let message_text = body.downcast_ref::<NSString>().map(|s| s.to_string());
            if !self.is_main_app_frame(unsafe { &message.frameInfo() }) || message_text.is_none() {
                reply.call((std::ptr::null_mut(), std::ptr::null_mut()));
                return;
            }
            let text = message_text.unwrap_or_default();
            if text == "ready" {
                self.end_quit_channel();
                *ivars.quit_reply.borrow_mut() = Some(reply.copy());
            } else if let Some((ticket, state)) = text.split_once(':') {
                if ticket.parse::<u64>() == Ok(ivars.quit_ticket.get())
                    && ivars.quit_state.get() == QuitState::CheckingDraft
                    && matches!(state, "dirty" | "clean")
                {
                    *ivars.quit_reply.borrow_mut() = Some(reply.copy());
                    ivars.quit_ticket.set(ivars.quit_ticket.get() + 1);
                    self.confirm_quit(Some(state == "clean"));
                } else {
                    reply.call((std::ptr::null_mut(), std::ptr::null_mut()));
                }
            } else {
                reply.call((std::ptr::null_mut(), std::ptr::null_mut()));
            }
        }
    }

    unsafe impl WKNavigationDelegate for Delegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn web_view_decide_action(
            &self,
            _web_view: &WKWebView,
            action: &WKNavigationAction,
            handler: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let app_url = self.ivars().app_url.borrow().clone();
            let (target, request, source) = unsafe {
                let target = match action.targetFrame() {
                    None => Target::NewWindow,
                    Some(frame) if frame.isMainFrame() => Target::MainFrame,
                    Some(_) => Target::OtherFrame,
                };
                (
                    target,
                    request_url(&action.request()),
                    action
                        .sourceFrame()
                        .and_then(|frame| request_url(&frame.request())),
                )
            };
            let details = link_action(action, &source, &request);
            match decide_navigation(app_url.as_deref(), target, request.as_deref(), &details) {
                Decision::Allow => handler.call((WKNavigationActionPolicy::Allow,)),
                Decision::Cancel => handler.call((WKNavigationActionPolicy::Cancel,)),
                Decision::CancelAndOpen(url) => {
                    handler.call((WKNavigationActionPolicy::Cancel,));
                    open_external(&url);
                }
            }
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn web_view_decide_response(
            &self,
            _web_view: &WKWebView,
            navigation: &WKNavigationResponse,
            handler: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let app_url = self.ivars().app_url.borrow().clone();
            let (is_main, response) =
                unsafe { (navigation.isForMainFrame(), navigation.response()) };
            let url = url_string(response.URL());
            let http = response.downcast_ref::<NSHTTPURLResponse>();
            let status = http.map(|http| http.statusCode());
            let mime = response.MIMEType().map(|mime| mime.to_string());
            if response_allowed(
                is_main,
                app_url.as_deref(),
                url.as_deref(),
                status,
                mime.as_deref(),
            ) {
                handler.call((WKNavigationResponsePolicy::Allow,));
            } else {
                handler.call((WKNavigationResponsePolicy::Cancel,));
                if is_main {
                    self.show_failure(
                        &format!("Could not open {NAME}"),
                        "The local server did not return the app page.",
                    );
                }
            }
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn web_view_did_commit(&self, _web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.end_quit_channel();
            self.ivars().page_available.set(true);
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn web_view_did_fail_provisional(
            &self,
            _web_view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.navigation_failed(error);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn web_view_did_fail(
            &self,
            _web_view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.navigation_failed(error);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn web_content_process_did_terminate(&self, _web_view: &WKWebView) {
            self.end_quit_channel();
            self.ivars().page_available.set(false);
            self.show_failure(
                "The app page stopped",
                &format!("Reopen {NAME} to restart it."),
            );
        }
    }

    unsafe impl WKUIDelegate for Delegate {
        #[unsafe(method(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn web_view_create(
            &self,
            _web_view: &WKWebView,
            _configuration: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> *mut WKWebView {
            let app_url = self.ivars().app_url.borrow().clone();
            let request = request_url(unsafe { &action.request() });
            let source = unsafe {
                action
                    .sourceFrame()
                    .and_then(|frame| request_url(&frame.request()))
            };
            let details = link_action(action, &source, &request);
            if let Some(url) = external_link(app_url.as_deref(), &details) {
                open_external(url);
            }
            std::ptr::null_mut()
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn web_view_alert(
            &self,
            _web_view: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            handler: &DynBlock<dyn Fn()>,
        ) {
            if !self.is_main_app_frame(frame) {
                handler.call(());
                return;
            }
            let handler = handler.copy();
            let alert = NSAlert::new(self.mtm());
            alert.setMessageText(message);
            alert.addButtonWithTitle(ns_string!("OK"));
            let done = RcBlock::new(move |_: NSModalResponse| handler.call(()));
            self.begin_sheet(&alert, &done);
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn web_view_confirm(
            &self,
            _web_view: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            handler: &DynBlock<dyn Fn(objc2::runtime::Bool)>,
        ) {
            if !self.is_main_app_frame(frame) {
                handler.call((objc2::runtime::Bool::NO,));
                return;
            }
            let handler = handler.copy();
            let alert = NSAlert::new(self.mtm());
            alert.setMessageText(message);
            alert
                .addButtonWithTitle(ns_string!("Continue"))
                .setKeyEquivalent(ns_string!(""));
            alert
                .addButtonWithTitle(ns_string!("Cancel"))
                .setKeyEquivalent(ns_string!("\r"));
            let done = RcBlock::new(move |response: NSModalResponse| {
                handler.call((objc2::runtime::Bool::new(response == FIRST_BUTTON),))
            });
            self.begin_sheet(&alert, &done);
        }
    }
);

const FIRST_BUTTON: NSModalResponse = 1000;

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(Ivars {
            quit_ticket: Cell::new(0),
            quit_reply: RefCell::new(None),
            window: OnceCell::new(),
            web_view: OnceCell::new(),
            server_running: Cell::new(false),
            server_input: RefCell::new(None),
            startup_output: RefCell::new(Vec::new()),
            startup_token: Cell::new(0),
            app_url: RefCell::new(None),
            page_available: Cell::new(false),
            failure_shown: Cell::new(false),
            quit_state: Cell::new(QuitState::Idle),
        });
        unsafe { msg_send![super(this), init] }
    }

    fn window(&self) -> &Retained<NSWindow> {
        self.ivars().window.get().expect("window")
    }

    fn web_view(&self) -> &Retained<WKWebView> {
        self.ivars().web_view.get().expect("web view")
    }

    fn is_main_app_frame(&self, frame: &WKFrameInfo) -> bool {
        let app_url = self.ivars().app_url.borrow().clone();
        let url = request_url(unsafe { &frame.request() });
        let main = unsafe { frame.isMainFrame() };
        main && is_app_page(app_url.as_deref(), url.as_deref())
    }

    fn begin_sheet(&self, alert: &NSAlert, done: &RcBlock<dyn Fn(NSModalResponse)>) {
        alert.beginSheetModalForWindow_completionHandler(self.window(), Some(done));
    }

    fn launch(&self) {
        let mtm = self.mtm();
        let application = NSApplication::sharedApplication(mtm);
        self.set_up_menu(&application);

        let configuration = unsafe { WKWebViewConfiguration::new(mtm) };
        unsafe {
            configuration
                .userContentController()
                .addScriptMessageHandlerWithReply_contentWorld_name(
                    ProtocolObject::from_ref(self),
                    &WKContentWorld::pageWorld(mtm),
                    ns_string!("svQuit"),
                );
            configuration.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            configuration
                .preferences()
                .setJavaScriptCanOpenWindowsAutomatically(false);
        }
        let web_view = unsafe {
            WKWebView::initWithFrame_configuration(
                mtm.alloc(),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)),
                &configuration,
            )
        };
        unsafe {
            web_view.setNavigationDelegate(Some(ProtocolObject::from_ref(self)));
            web_view.setUIDelegate(Some(ProtocolObject::from_ref(self)));
            web_view.setUnderPageBackgroundColor(Some(
                &NSColor::colorWithSRGBRed_green_blue_alpha(0.14, 0.15, 0.16, 1.0),
            ));
        }

        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                mtm.alloc(),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1160.0, 780.0)),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str(NAME));
        window.setContentMinSize(NSSize::new(480.0, 360.0));
        window.setContentView(Some(&web_view));
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        window.center();
        window.makeKeyAndOrderFront(None);
        let _ = self.ivars().web_view.set(web_view);
        let _ = self.ivars().window.set(window);

        if application.respondsToSelector(sel!(activate)) {
            let _: () = unsafe { msg_send![&*application, activate] };
        } else {
            #[allow(deprecated)]
            application.activateIgnoringOtherApps(true);
        }

        self.start_server();
    }

    fn set_up_menu(&self, application: &NSApplication) {
        let mtm = self.mtm();
        let main_menu = NSMenu::new(mtm);
        let title = |text: &str| NSString::from_str(text);
        let app_menu = NSMenu::initWithTitle(mtm.alloc(), &title(NAME));
        let add = |menu: &NSMenu, label: &str, action: Option<objc2::runtime::Sel>, key: &str| unsafe {
            menu.addItemWithTitle_action_keyEquivalent(&title(label), action, &title(key))
        };
        add(
            &app_menu,
            &format!("About {NAME}"),
            Some(sel!(orderFrontStandardAboutPanel:)),
            "",
        );
        app_menu.addItem(&NSMenuItem::separatorItem(mtm));
        add(&app_menu, &format!("Hide {NAME}"), Some(sel!(hide:)), "h");
        add(
            &app_menu,
            "Hide Others",
            Some(sel!(hideOtherApplications:)),
            "h",
        )
        .setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
        add(
            &app_menu,
            "Show All",
            Some(sel!(unhideAllApplications:)),
            "",
        );
        app_menu.addItem(&NSMenuItem::separatorItem(mtm));
        add(
            &app_menu,
            &format!("Quit {NAME}"),
            Some(sel!(terminate:)),
            "q",
        );

        let edit_menu = NSMenu::initWithTitle(mtm.alloc(), &title("Edit"));
        add(&edit_menu, "Undo", Some(sel!(undo:)), "z");
        add(&edit_menu, "Redo", Some(sel!(redo:)), "z").setKeyEquivalentModifierMask(
            NSEventModifierFlags::Command | NSEventModifierFlags::Shift,
        );
        edit_menu.addItem(&NSMenuItem::separatorItem(mtm));
        add(&edit_menu, "Cut", Some(sel!(cut:)), "x");
        add(&edit_menu, "Copy", Some(sel!(copy:)), "c");
        add(&edit_menu, "Paste", Some(sel!(paste:)), "v");
        add(&edit_menu, "Select All", Some(sel!(selectAll:)), "a");

        let window_menu = NSMenu::initWithTitle(mtm.alloc(), &title("Window"));
        add(&window_menu, "Close", Some(sel!(performClose:)), "w");
        add(
            &window_menu,
            "Minimize",
            Some(sel!(performMiniaturize:)),
            "m",
        );
        for menu in [&app_menu, &edit_menu, &window_menu] {
            let item = NSMenuItem::new(mtm);
            item.setSubmenu(Some(menu));
            main_menu.addItem(&item);
        }
        application.setWindowsMenu(Some(&window_menu));
        application.setMainMenu(Some(&main_menu));
    }

    fn start_server(&self) {
        let server = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join(SERVER_NAME)));
        let Some(server) = server.filter(|path| {
            std::fs::metadata(path)
                .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        }) else {
            self.show_failure(
                &format!("Could not start {NAME}"),
                "The app bundle is missing its local server. Reinstall the app and try again.",
            );
            return;
        };

        let mut command = Command::new(&server);
        command.arg("desktop-server");
        if let Some(directory) = data_directory_override(
            std::env::var_os("SKILL_VISUALIZER_DATA").is_some(),
            NSUserDefaults::standardUserDefaults()
                .stringForKey(ns_string!("DataDirectory"))
                .map(|value| value.to_string())
                .as_deref(),
        ) {
            command.env("SKILL_VISUALIZER_DATA", directory);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                self.show_failure(&format!("Could not start {NAME}"), &error.to_string());
                return;
            }
        };

        let ivars = self.ivars();
        ivars.server_running.set(true);
        *ivars.server_input.borrow_mut() = child.stdin.take();
        let mut output = child.stdout.take().expect("piped stdout");
        thread::spawn(move || {
            let mut chunk = [0u8; 1024];
            loop {
                let read = output.read(&mut chunk).unwrap_or(0);
                let bytes = chunk[..read].to_vec();
                let ended = read == 0;
                on_main(move |delegate| delegate.read_server_output(&bytes, ended));
                if ended {
                    break;
                }
            }
        });
        thread::spawn(move || {
            let status = child.wait();
            on_main(move |delegate| delegate.server_exited(status));
        });

        let token = ivars.startup_token.get() + 1;
        ivars.startup_token.set(token);
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(STARTUP_SECONDS));
            on_main(move |delegate| {
                if delegate.ivars().startup_token.get() == token
                    && delegate.ivars().app_url.borrow().is_none()
                {
                    delegate.show_failure(
                        &format!("Could not start {NAME}"),
                        "The local server did not respond within 30 seconds.",
                    );
                }
            });
        });
    }

    fn read_server_output(&self, bytes: &[u8], ended: bool) {
        let ivars = self.ivars();
        if ivars.app_url.borrow().is_some()
            || ivars.failure_shown.get()
            || ivars.quit_state.get() != QuitState::Idle
            || !ivars.server_running.get()
        {
            return;
        }
        let parsed = {
            let mut buffer = ivars.startup_output.borrow_mut();
            buffer.extend_from_slice(bytes);
            parse_handshake(&buffer, ended)
        };
        let title = format!("Could not start {NAME}");
        match parsed {
            Handshake::Url(url) => {
                ivars.startup_token.set(ivars.startup_token.get() + 1);
                ivars.startup_output.borrow_mut().clear();
                *ivars.app_url.borrow_mut() = Some(url.clone());
                if let Some(target) = NSURL::URLWithString(&NSString::from_str(&url)) {
                    let request = NSURLRequest::requestWithURL(&target);
                    unsafe { self.web_view().loadRequest(&request) };
                }
            }
            Handshake::Invalid => {
                self.show_failure(&title, "The local server returned an invalid address.")
            }
            Handshake::NoAddress => {
                self.show_failure(&title, "The local server did not provide an address.")
            }
            Handshake::Closed => {
                self.show_failure(&title, "The local server closed its startup connection.")
            }
            Handshake::Pending => {}
        }
    }

    fn close_server_input(&self) {
        let ivars = self.ivars();
        ivars.startup_token.set(ivars.startup_token.get() + 1);
        ivars.server_input.borrow_mut().take();
    }

    fn server_exited(&self, status: std::io::Result<ExitStatus>) {
        let ivars = self.ivars();
        if !ivars.server_running.get() {
            return;
        }
        self.close_server_input();
        ivars.server_running.set(false);
        match ivars.quit_state.get() {
            QuitState::StoppingServer => {
                NSApplication::sharedApplication(self.mtm())
                    .replyToApplicationShouldTerminate(true);
            }
            QuitState::Idle => {
                let reason = match status {
                    Ok(status) => exit_reason(status),
                    Err(error) => error.to_string(),
                };
                self.show_failure(
                    "The local server stopped",
                    &format!("The server stopped with {reason}. Reopen {NAME} to restart it."),
                );
            }
            QuitState::CheckingDraft => {}
        }
    }

    fn end_quit_channel(&self) {
        if let Some(reply) = self.ivars().quit_reply.borrow_mut().take() {
            reply.call((std::ptr::null_mut(), std::ptr::null_mut()));
        }
    }

    fn should_terminate(&self) -> NSApplicationTerminateReply {
        let ivars = self.ivars();
        if ivars.quit_state.get() != QuitState::Idle {
            return NSApplicationTerminateReply::TerminateLater;
        }
        if self.window().attachedSheet().is_some() {
            return NSApplicationTerminateReply::TerminateCancel;
        }

        if ivars.page_available.get() {
            ivars.quit_state.set(QuitState::CheckingDraft);
            let ticket = ivars.quit_ticket.get() + 1;
            ivars.quit_ticket.set(ticket);
            let reply = ivars.quit_reply.borrow_mut().take();
            let reply_available = reply.is_some();
            if let Some(reply) = reply {
                let value = NSString::from_str(&ticket.to_string());
                reply.call((
                    Retained::as_ptr(&value).cast_mut().cast(),
                    std::ptr::null_mut(),
                ));
            }
            let wait = if reply_available {
                Duration::from_secs(2)
            } else {
                Duration::ZERO
            };
            thread::spawn(move || {
                thread::sleep(wait);
                on_main(move |delegate| {
                    let ivars = delegate.ivars();
                    if ivars.quit_state.get() == QuitState::CheckingDraft
                        && ivars.quit_ticket.get() == ticket
                    {
                        ivars.quit_ticket.set(ticket + 1);
                        delegate.confirm_quit(None);
                    }
                });
            });
            return NSApplicationTerminateReply::TerminateLater;
        }

        if !ivars.server_running.get() {
            return NSApplicationTerminateReply::TerminateNow;
        }
        ivars.quit_state.set(QuitState::StoppingServer);
        self.close_server_input();
        NSApplicationTerminateReply::TerminateLater
    }

    fn confirm_quit(&self, can_leave: Option<bool>) {
        if can_leave == Some(true) {
            self.finish_quit();
            return;
        }
        if self.window().attachedSheet().is_some() {
            self.cancel_quit();
            return;
        }

        let alert = NSAlert::new(self.mtm());
        alert.setAlertStyle(NSAlertStyle::Warning);
        if can_leave == Some(false) {
            alert.setMessageText(ns_string!("You have unsaved changes."));
            alert.setInformativeText(&NSString::from_str(&format!(
                "Discard them and quit {NAME}?"
            )));
            alert.addButtonWithTitle(ns_string!("Discard and Quit"));
        } else {
            alert.setMessageText(ns_string!("Could not check for unsaved changes."));
            alert.setInformativeText(ns_string!("Quitting may discard your current draft."));
            alert.addButtonWithTitle(ns_string!("Quit"));
        }
        alert
            .buttons()
            .objectAtIndex(0)
            .setKeyEquivalent(ns_string!(""));
        alert
            .addButtonWithTitle(ns_string!("Cancel"))
            .setKeyEquivalent(ns_string!("\r"));
        let this = self.retain();
        let done = RcBlock::new(move |response: NSModalResponse| {
            if response == FIRST_BUTTON {
                this.finish_quit();
            } else {
                this.cancel_quit();
            }
        });
        self.begin_sheet(&alert, &done);
    }

    fn cancel_quit(&self) {
        self.ivars().quit_state.set(QuitState::Idle);
        NSApplication::sharedApplication(self.mtm()).replyToApplicationShouldTerminate(false);
    }

    fn finish_quit(&self) {
        self.ivars().quit_state.set(QuitState::StoppingServer);
        if self.ivars().server_running.get() {
            self.close_server_input();
        } else {
            NSApplication::sharedApplication(self.mtm()).replyToApplicationShouldTerminate(true);
        }
    }

    fn show_failure(&self, title: &str, message: &str) {
        let ivars = self.ivars();
        if ivars.failure_shown.get() || ivars.quit_state.get() != QuitState::Idle {
            return;
        }
        ivars.failure_shown.set(true);
        self.close_server_input();
        let alert = NSAlert::new(self.mtm());
        alert.setAlertStyle(NSAlertStyle::Critical);
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(message));
        let quit = !ivars.page_available.get();
        alert.addButtonWithTitle(if quit {
            ns_string!("Quit")
        } else {
            ns_string!("OK")
        });
        let this = self.retain();
        let done = RcBlock::new(move |_: NSModalResponse| {
            if quit {
                NSApplication::sharedApplication(this.mtm()).terminate(None);
            }
        });
        self.begin_sheet(&alert, &done);
    }

    fn navigation_failed(&self, error: &NSError) {
        if error.domain().isEqualToString(unsafe { NSURLErrorDomain })
            && error.code() == NSURLErrorCancelled
        {
            return;
        }
        self.show_failure(
            &format!("Could not open {NAME}"),
            &error.localizedDescription().to_string(),
        );
    }
}

pub fn run() {
    let mtm = MainThreadMarker::new().expect("main thread");
    let application = NSApplication::sharedApplication(mtm);
    let delegate = Delegate::new(mtm);
    DELEGATE.with(|slot| *slot.borrow_mut() = Some(delegate.clone()));
    application.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    application.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    application.run();
}
