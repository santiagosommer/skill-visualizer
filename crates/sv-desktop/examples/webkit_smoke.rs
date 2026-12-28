#[cfg(target_os = "macos")]
mod smoke {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use block2::{DynBlock, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    use objc2_foundation::{
        NSDate, NSDefaultRunLoopMode, NSError, NSObject, NSPoint, NSRect, NSRunLoop, NSSize,
        NSString, NSURLRequest, NSURL,
    };
    use objc2_web_kit::{
        WKContentWorld, WKNavigation, WKNavigationDelegate, WKScriptMessage,
        WKScriptMessageHandlerWithReply, WKUserContentController, WKWebView,
        WKWebViewConfiguration, WKWebsiteDataStore,
    };

    type Reply = RcBlock<dyn Fn(*mut AnyObject, *mut NSString)>;
    struct Flags {
        channel: RefCell<Option<Reply>>,
        pending: RefCell<Option<Reply>>,
        finished: Cell<bool>,
        failure: RefCell<Option<String>>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "SVSmokeDelegate"]
        #[ivars = Rc<Flags>]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl WKScriptMessageHandlerWithReply for Delegate {
            #[unsafe(method(userContentController:didReceiveScriptMessage:replyHandler:))]
            fn message(&self,_controller:&WKUserContentController,message:&WKScriptMessage,reply:&DynBlock<dyn Fn(*mut AnyObject,*mut NSString)>) {
                let flags=self.ivars();
                let body=unsafe {message.body()};
                if unsafe {message.name()}.to_string()=="svSmoke" {
                    if let Some(channel)=flags.channel.borrow_mut().take() {
                        *flags.pending.borrow_mut()=Some(reply.copy());
                        channel.call((Retained::as_ptr(&body).cast_mut(),std::ptr::null_mut()));
                    } else {reply.call((std::ptr::null_mut(),std::ptr::null_mut()));}
                } else {
                    *flags.channel.borrow_mut()=Some(reply.copy());
                    if let Some(pending)=flags.pending.borrow_mut().take(){pending.call((Retained::as_ptr(&body).cast_mut(), std::ptr::null_mut()));}
                }
            }
        }
        unsafe impl WKNavigationDelegate for Delegate {
            #[unsafe(method(webView:didFinishNavigation:))]
            fn did_finish(&self, _web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
                self.ivars().finished.set(true);
            }

            #[unsafe(method(webView:didFailNavigation:withError:))]
            fn did_fail(
                &self,
                _web_view: &WKWebView,
                _navigation: Option<&WKNavigation>,
                error: &NSError,
            ) {
                *self.ivars().failure.borrow_mut() = Some(error.localizedDescription().to_string());
            }

            #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
            fn did_fail_provisional(
                &self,
                _web_view: &WKWebView,
                _navigation: Option<&WKNavigation>,
                error: &NSError,
            ) {
                *self.ivars().failure.borrow_mut() = Some(error.localizedDescription().to_string());
            }
        }
    );

    impl Delegate {
        fn new(mtm: MainThreadMarker, flags: Rc<Flags>) -> Retained<Self> {
            let this = mtm.alloc::<Self>().set_ivars(flags);
            unsafe { msg_send![super(this), init] }
        }
    }

    fn spin(milliseconds: u64) {
        let until = NSDate::dateWithTimeIntervalSinceNow(milliseconds as f64 / 1000.0);
        unsafe {
            NSRunLoop::currentRunLoop().runMode_beforeDate(NSDefaultRunLoopMode, &until);
        }
    }

    pub fn run(url: &str) -> Result<String, String> {
        let port = url
            .strip_prefix("http://127.0.0.1:")
            .and_then(|s| s.strip_suffix("/probe.html#webkit"))
            .and_then(|s| s.parse::<u16>().ok());
        if !port.is_some_and(|p| p > 0) {
            return Err("Expected the isolated loopback probe URL".into());
        }
        let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
        let application = NSApplication::sharedApplication(mtm);
        application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let flags = Rc::new(Flags {
            channel: RefCell::new(None),
            pending: RefCell::new(None),
            finished: Cell::new(false),
            failure: RefCell::new(None),
        });
        let delegate = Delegate::new(mtm, flags.clone());
        let configuration = unsafe { WKWebViewConfiguration::new(mtm) };
        unsafe {
            for name in ["svQuit", "svSmoke"] {
                configuration
                    .userContentController()
                    .addScriptMessageHandlerWithReply_contentWorld_name(
                        ProtocolObject::from_ref(&*delegate),
                        &WKContentWorld::pageWorld(mtm),
                        &NSString::from_str(name),
                    );
            }
            configuration.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        }
        let web_view = unsafe {
            WKWebView::initWithFrame_configuration(
                mtm.alloc(),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1100.0, 760.0)),
                &configuration,
            )
        };
        unsafe { web_view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
        let target =
            NSURL::URLWithString(&NSString::from_str(url)).ok_or("the URL is not valid")?;
        unsafe { web_view.loadRequest(&NSURLRequest::requestWithURL(&target)) };

        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            spin(50);
            if let Some(error) = flags.failure.borrow().as_ref() {
                return Err(error.clone());
            }
            let title = unsafe { web_view.title() }
                .map(|s| s.to_string())
                .unwrap_or_default();
            if flags.finished.get() {
                if let Some(result) = title.strip_prefix("PASS ") {
                    return Ok(result.to_owned());
                }
                if let Some(error) = title.strip_prefix("FAIL ") {
                    return Err(error.to_owned());
                }
            }
            if Instant::now() >= deadline {
                return Err(format!("WKWebView timed out: {title}"));
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn main() {
    let Some(url) = std::env::args().nth(1) else {
        eprintln!("usage: webkit_smoke <url>");
        std::process::exit(2);
    };
    match smoke::run(&url) {
        Ok(report) => println!("webkit-smoke ok {report}"),
        Err(error) => {
            println!("webkit-smoke FAIL {error}");
            std::process::exit(1);
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("webkit_smoke runs on macOS only");
    std::process::exit(2);
}
