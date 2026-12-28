use skill_visualizer::demo::{build_demo, create_sandbox};
use skill_visualizer::{checkout_dir, create_app, default_home, App, AppOptions, ServerHandle};
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::process::ExitCode;
use std::sync::atomic::{AtomicI32, Ordering};
use sv_adapters::filesystem;

static WAKE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_signal(_: libc::c_int) {
    let fd = WAKE.load(Ordering::SeqCst);
    if fd >= 0 {
        let byte = 1u8;
        unsafe {
            libc::write(fd, &byte as *const u8 as *const libc::c_void, 1);
        }
    }
}

struct Waiter {
    read_fd: i32,
}

fn install_signals() -> Waiter {
    let mut fds = [0i32; 2];
    unsafe {
        libc::pipe(fds.as_mut_ptr());
        WAKE.store(fds[1], Ordering::SeqCst);
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
    }
    Waiter { read_fd: fds[0] }
}

impl Waiter {
    fn wait(&self) {
        let mut byte = 0u8;
        loop {
            let count =
                unsafe { libc::read(self.read_fd, &mut byte as *mut u8 as *mut libc::c_void, 1) };
            if count >= 0 || std::io::Error::last_os_error().kind() != ErrorKind::Interrupted {
                return;
            }
        }
    }
}

fn watch_stdin() {
    std::thread::spawn(|| {
        let mut sink = [0u8; 1024];
        let mut stdin = std::io::stdin();
        while matches!(stdin.read(&mut sink), Ok(count) if count > 0) {}
        on_signal(0);
    });
}

fn port_from_env(default: f64) -> Result<u16, String> {
    let value = match std::env::var("PORT") {
        Ok(text) => text.trim().parse::<f64>().unwrap_or(f64::NAN),
        Err(_) => default,
    };
    if value.fract() != 0.0 || !(1.0..=65535.0).contains(&value) {
        return Err("PORT must be a port number between 1 and 65535.".into());
    }
    Ok(value as u16)
}

fn bind(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind(("127.0.0.1", port))
}

fn serve(app: App, listener: TcpListener) -> Result<ServerHandle, String> {
    app.serve(listener).map_err(|fail| fail.message)
}

fn announce(line: String) {
    let mut out = std::io::stdout();
    let _ = out.write_all(line.as_bytes());
    let _ = out.flush();
}

fn start() -> Result<(), String> {
    let port = port_from_env(4317.0)?;
    let app = create_app(AppOptions::default()).map_err(|fail| fail.message)?;
    let waiter = install_signals();
    let listener = bind(port).map_err(|error| {
        if error.kind() == ErrorKind::AddrInUse {
            format!("Port {port} is in use. Use PORT=4318 cargo xtask start.")
        } else {
            error.to_string()
        }
    })?;
    let handle = serve(app, listener)?;
    announce(format!("Skill Visualizer · http://127.0.0.1:{port}\n"));
    waiter.wait();
    handle.shutdown();
    Ok(())
}

fn demo() -> Result<(), String> {
    let port = port_from_env(4318.0)?;
    let sandbox = create_sandbox().map_err(|fail| fail.message)?;
    let waiter = install_signals();
    let store = build_demo(&sandbox).map_err(|fail| fail.message)?;
    let app = create_app(AppOptions {
        store: Some(store),
        demo: true,
        ..AppOptions::default()
    })
    .map_err(|fail| fail.message)?;
    let listener = bind(port).map_err(|error| {
        if error.kind() == ErrorKind::AddrInUse {
            format!("listen EADDRINUSE: address already in use 127.0.0.1:{port}")
        } else {
            error.to_string()
        }
    })?;
    let handle = serve(app, listener)?;
    announce(format!(
        "Isolated demo · http://127.0.0.1:{port}\nTest files: {}\n",
        sandbox.home
    ));
    waiter.wait();
    handle.shutdown();
    Ok(())
}

fn desktop_server() -> Result<(), String> {
    let home = default_home().map_err(|fail| fail.message)?;
    let data = std::env::var("SKILL_VISUALIZER_DATA").unwrap_or_else(|_| {
        filesystem::join(&[&home, "Library", "Application Support", "Skill Visualizer"])
    });
    let app = create_app(AppOptions {
        home_dir: Some(home),
        data_dir: Some(data),
        ..AppOptions::default()
    })
    .map_err(|fail| fail.message)?;
    let waiter = install_signals();
    let listener = bind(0).map_err(|error| error.to_string())?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    let handle = serve(app, listener)?;
    announce(format!("http://127.0.0.1:{port}/\n"));
    watch_stdin();
    waiter.wait();
    handle.shutdown();
    Ok(())
}

fn main() -> ExitCode {
    let command = std::env::args().nth(1);
    let result = match command.as_deref() {
        None | Some("start") => start(),
        Some("demo") => demo(),
        Some("desktop-server") => desktop_server(),
        Some(other) => Err(format!(
            "Unknown command {other}. Use start, demo or desktop-server (checkout: {}).",
            checkout_dir()
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
