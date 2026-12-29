//! Settings → Account: the signed-in state and what the section shows. Network work goes
//! through `sync_client` on a background thread, one job at a time; library sync will use
//! `sync_client` directly, not this.

use crate::connection::{Connection, Round, Shown, TICK};
use crate::localserver::{self, Met, ServerId};
use crate::sync_client::{AccountChange, AdminAccount, Client, Me, Refused};
use crate::syncserver::{Asked, ServerName, SyncServer};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What the section is busy with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Loading,
    Connecting,
    SigningIn,
    SigningOut,
    ChangingPassword,
    RemovingDevice,
    AddingAccount,
    ResettingPassword,
    ChangingAccount,
}

impl Job {
    pub fn label(self) -> &'static str {
        match self {
            Job::Loading => "Loading…",
            Job::Connecting => "Connecting…",
            Job::SigningIn => "Signing in…",
            Job::SigningOut => "Signing out…",
            Job::ChangingPassword => "Changing the password…",
            Job::RemovingDevice => "Signing out the computer…",
            Job::AddingAccount => "Adding the account…",
            Job::ResettingPassword => "Resetting the password…",
            Job::ChangingAccount => "Saving…",
        }
    }
}

/// A server on the local network whose Server Code a person has to compare. Until they say it
/// matches, it's sent nothing about this computer or the account.
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub met: Met,
    pub code: String,
    /// It says it's a server this computer knows, but has another key.
    pub changed: bool,
}

/// Everything the Account section shows.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct View {
    /// None: no server.
    pub server: Option<ServerName>,
    /// How to show that server.
    pub shown: Shown,
    /// The Server Code to compare before going on.
    pub check: Option<Check>,
    pub signed_in: bool,
    pub me: Me,
    /// Everyone's accounts (admins).
    pub accounts: Vec<AdminAccount>,
    pub busy: Option<Job>,
    pub error: Option<String>,
    pub notice: Option<String>,
    /// A password the server made up, shown once: (for whom, password).
    pub made_up: Option<(String, String)>,
    /// The last job that worked, with a count so each success is seen once.
    pub done: Option<(Job, u64)>,
}

pub struct Account {
    view: Mutex<View>,
    token: Mutex<Option<String>>,
    device_name: String,
    pub connection: Connection,
    /// Keeps the server's name in this computer's settings (None: no server).
    save_server: Box<dyn Fn(Option<&ServerName>) + Send + Sync>,
    changed: Box<dyn Fn() + Send + Sync>,
}

impl Account {
    /// Starts signed out; a saved sign-in is read from the keychain in the background (the
    /// keychain may ask permission, which must not hold up the window).
    /// `earlier` is the server that builds before 0.86.0 filled in and didn't save: a computer still
    /// signed in to it keeps it.
    pub fn new(
        server: Option<String>,
        earlier: Option<ServerName>,
        device_name: String,
        connection: Connection,
        save_server: impl Fn(Option<&ServerName>) + Send + Sync + 'static,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Account> {
        let server = server.and_then(|s| ServerName::from_saved(&s));
        connection.use_server(server.as_ref());
        let a = Arc::new(Account {
            view: Mutex::new(View { server, ..Default::default() }),
            token: Mutex::new(None),
            device_name,
            connection,
            save_server: Box::new(save_server),
            changed: Box::new(changed),
        });
        let weak = Arc::downgrade(&a);
        let keep_up = move || {
            let mut round = Round::default();
            let mut asked = Asked::Now;
            loop {
                let Some(a) = weak.upgrade() else { return };
                if a.connection.keep_up(&mut round, asked, a.staying_client()) {
                    (a.changed)();
                }
                let wake = a.connection.wake.clone();
                drop(a);
                asked = wake.wait(TICK);
            }
        };
        if let Err(e) = std::thread::Builder::new().name("server connection".into()).spawn(keep_up) {
            eprintln!("warning: the server's local address isn't looked for: {e}");
        }
        a.job(Job::Loading, |a| {
            let saved = a.view.lock().unwrap().server.clone();
            let server = match saved {
                Some(server) => server,
                None => {
                    let signed_in = |s: &ServerName| crate::keychain::get(s).is_some();
                    let Some(kept) = earlier.and_then(|s| ServerName::typed(s.saved()).ok()).filter(signed_in) else { return Ok(None) };
                    a.use_server(Some(&kept));
                    kept
                }
            };
            let Some(token) = crate::keychain::get(&server) else { return Ok(None) };
            *a.token.lock().unwrap() = Some(token);
            a.view.lock().unwrap().signed_in = true;
            a.load().map(|_| None)
        });
        a
    }

    pub fn view(&self) -> View {
        let mut v = self.view.lock().unwrap().clone();
        v.shown = v.server.as_ref().map(|s| self.connection.shown(s)).unwrap_or_default();
        v
    }

    /// Requests with this computer's sign-in (None when signed out), for library sync.
    pub fn signed_in_client(&self) -> Option<Client> {
        let token = self.token.lock().unwrap().clone()?;
        Some(Client::new(self.connection.server()?, Some(token)))
    }

    /// The same, but also None while this computer is signing out.
    pub fn staying_client(&self) -> Option<Client> {
        let server = {
            let v = self.view.lock().unwrap();
            if !v.signed_in || v.busy == Some(Job::SigningOut) {
                return None;
            }
            v.server.clone()
        };
        self.signed_in_client().filter(|c| Some(c.name()) == server.as_ref())
    }

    pub fn device_name(&self) -> String {
        self.device_name.clone()
    }

    fn client(&self) -> Result<Client, Refused> {
        self.signed_in_client().ok_or_else(|| Refused::Other("Sign in first.".into()))
    }

    /// Runs `job` on a background thread. Its error is shown; a refused sign-in signs this
    /// computer out. Returns false when another job is running (buttons are off then).
    fn job(self: &Arc<Self>, kind: Job, job: impl FnOnce(&Arc<Account>) -> Result<Option<String>, Refused> + Send + 'static) -> bool {
        {
            let mut v = self.view.lock().unwrap();
            if v.busy.is_some() {
                return false;
            }
            v.busy = Some(kind);
            v.error = None;
            v.notice = None;
        }
        (self.changed)();
        let me = self.clone();
        std::thread::spawn(move || {
            let result = job(&me);
            if let Err(Refused::SignedOut(_)) = &result {
                me.forget();
            }
            {
                let mut v = me.view.lock().unwrap();
                v.busy = None;
                match result {
                    Ok(notice) => {
                        v.notice = notice;
                        let n = v.done.map_or(1, |(_, n)| n + 1);
                        v.done = Some((kind, n));
                    }
                    Err(e) => v.error = Some(e.message()),
                }
            }
            (me.changed)();
        });
        true
    }

    /// Signs this computer out locally (the keychain is touched with no lock held).
    fn forget(&self) {
        let server = {
            let mut v = self.view.lock().unwrap();
            v.signed_in = false;
            v.me = Me::default();
            v.accounts.clear();
            v.made_up = None;
            v.server.clone()
        };
        *self.token.lock().unwrap() = None;
        if let Some(server) = server {
            crate::keychain::delete(&server);
        }
    }

    /// Reloads this account (and everyone's, for admins).
    fn load(&self) -> Result<(), Refused> {
        let c = self.client()?;
        let me = c.me()?;
        let accounts = if me.user.admin { c.accounts()? } else { Vec::new() };
        let mut v = self.view.lock().unwrap();
        v.me = me;
        v.accounts = accounts;
        Ok(())
    }

    fn use_server(&self, server: Option<&ServerName>) {
        self.view.lock().unwrap().server = server.cloned();
        self.connection.use_server(server);
        (self.save_server)(server);
    }

    /// Takes a server's address as typed once a sync server answers there.
    pub fn connect(self: &Arc<Self>, typed: String) {
        if let Some(at) = localserver::typed(&typed) {
            return self.connect_locally(vec![at]);
        }
        self.job(Job::Connecting, move |a| {
            let server = ServerName::typed(&typed)?;
            if a.view.lock().unwrap().signed_in {
                return Err("Sign out before changing the server.".to_string().into());
            }
            Client::new(SyncServer::at_web(server.clone()), None).hello()?;
            a.use_server(Some(&a.connection.name_at(server)));
            Ok(None)
        });
    }

    /// Connects to a server from the list of those on this network.
    pub fn connect_nearby(self: &Arc<Self>, id: &ServerId) {
        self.connect_locally(self.connection.nearby.addresses(id));
    }

    /// Meets the server at one of these addresses on the local network. One this computer knows, with
    /// the key it knows, is used at once. For any other, a person compares the Server Code first.
    fn connect_locally(self: &Arc<Self>, addresses: Vec<SocketAddr>) {
        self.job(Job::Connecting, move |a| {
            if a.view.lock().unwrap().signed_in {
                return Err("Sign out before changing the server.".to_string().into());
            }
            let mut other = None;
            for met in localserver::meet_all(&addresses, Duration::from_secs(5)) {
                if a.connection.recognizes(&met) {
                    a.use_server(Some(&a.connection.trust(&met)));
                    return Ok(None);
                }
                other.get_or_insert(met);
            }
            let Some(met) = other else { return Err(nobody_there(&addresses).into()) };
            let check = Check { code: met.key.code(), changed: a.connection.changed(&met), met };
            a.view.lock().unwrap().check = Some(check);
            Ok(None)
        });
    }

    /// The server in use has another key on this network: gets its new Server Code to compare.
    pub fn check_again(self: &Arc<Self>) {
        self.job(Job::Connecting, |a| {
            let places = a.connection.places();
            let mut other = None;
            for met in localserver::meet_all(&places, Duration::from_secs(5)) {
                if a.connection.recognizes(&met) {
                    a.connection.wake.ask(Asked::Now);
                    return Ok(None);
                }
                if a.connection.changed(&met) {
                    other.get_or_insert(met);
                }
            }
            let Some(met) = other else { return Err(nobody_there(&places).into()) };
            a.view.lock().unwrap().check = Some(Check { code: met.key.code(), changed: true, met });
            Ok(None)
        });
    }

    /// Looks for the best way to the server now (Sync Now).
    pub fn look_now(&self) {
        self.connection.wake.ask(Asked::Now);
    }

    /// A person says the Server Code matches: this server is used from now on.
    pub fn code_matches(self: &Arc<Self>) {
        self.job(Job::Connecting, |a| {
            let Some(check) = a.view.lock().unwrap().check.take() else { return Ok(None) };
            a.use_server(Some(&a.connection.trust(&check.met)));
            Ok(None)
        });
    }

    /// The Server Code doesn't match, or wasn't compared: nothing is kept.
    pub fn forget_check(&self) {
        self.view.lock().unwrap().check = None;
        (self.changed)();
    }

    /// Goes back to working without a server (signed out only).
    pub fn remove_server(&self) {
        {
            let v = self.view.lock().unwrap();
            if v.signed_in || v.busy.is_some() {
                return;
            }
        }
        self.use_server(None);
        self.clear_error();
    }

    pub fn clear_error(&self) {
        self.view.lock().unwrap().error = None;
        (self.changed)();
    }

    pub fn sign_in(self: &Arc<Self>, email: String, password: String) {
        let device = self.device_name.clone();
        self.job(Job::SigningIn, move |a| {
            if email.trim().is_empty() || password.is_empty() {
                return Err("Enter your email and password.".to_string().into());
            }
            let Some(server) = a.connection.server() else {
                return Err("Add your sync server first.".to_string().into());
            };
            let token = Client::new(server.clone(), None).login(&email, &password, &device)?;
            // The same server may have another name here, from signing in to it another way.
            let mut name = server.name().clone();
            if let Ok(Some(about)) = Client::new(server, Some(token.clone())).about() {
                let known = a.connection.signed_in_to(&name, &about);
                if known != name {
                    a.use_server(Some(&known));
                    name = known;
                }
            }
            crate::keychain::set(&name, &token)?;
            *a.token.lock().unwrap() = Some(token);
            a.view.lock().unwrap().signed_in = true;
            // Signed in even if this first load fails; reopening Settings tries again.
            if let Err(e) = a.load() {
                return Err(Refused::Other(format!("Signed in, but your account couldn't be loaded: {}", e.message())));
            }
            Ok(None)
        });
    }

    /// Reloads (Settings → Account opened); does nothing signed out or while busy.
    pub fn refresh(self: &Arc<Self>) {
        if self.view.lock().unwrap().signed_in {
            self.job(Job::Loading, |a| a.load().map(|_| None));
        }
    }

    pub fn sign_out(self: &Arc<Self>) {
        self.job(Job::SigningOut, |a| {
            let _ = a.client().and_then(|c| c.logout());
            a.forget();
            Ok(None)
        });
    }

    pub fn change_password(self: &Arc<Self>, old: String, new: String, repeat: String) {
        self.job(Job::ChangingPassword, move |a| {
            if new != repeat {
                return Err("The new passwords don't match.".to_string().into());
            }
            a.client()?.change_password(&old, &new)?;
            a.load()?;
            Ok(Some("Password changed. Your other computers were signed out.".into()))
        });
    }

    pub fn remove_device(self: &Arc<Self>, id: String) {
        self.job(Job::RemovingDevice, move |a| {
            a.client()?.remove_device(&id)?;
            a.load()?;
            Ok(Some("Computer signed out.".into()))
        });
    }

    // ---------------------------------------------------------------- admins

    fn account(&self, id: &str) -> Option<AdminAccount> {
        self.view.lock().unwrap().accounts.iter().find(|u| u.user.id == id).cloned()
    }

    pub fn add_account(self: &Arc<Self>, name: String, email: String, password: String, admin: bool) {
        self.job(Job::AddingAccount, move |a| {
            let (user, made_up) = a.client()?.add_account(&name, &email, (!password.is_empty()).then_some(password.as_str()), admin)?;
            if let Some(p) = made_up {
                a.view.lock().unwrap().made_up = Some((user.email.clone(), p));
            }
            a.load()?;
            Ok(Some(format!("Added {}.", user.name)))
        });
    }

    pub fn reset_password(self: &Arc<Self>, id: String) {
        self.job(Job::ResettingPassword, move |a| {
            let who = a.account(&id).map(|u| u.user).unwrap_or_default();
            if let Some(p) = a.client()?.reset_password(&id)? {
                a.view.lock().unwrap().made_up = Some((who.email.clone(), p));
            }
            a.load()?;
            Ok(Some(format!("New password for {}. Their computers were signed out.", who.name)))
        });
    }

    pub fn change_account(self: &Arc<Self>, id: String, change: AccountChange) {
        self.job(Job::ChangingAccount, move |a| {
            let who = a.account(&id).map(|u| u.user.name).unwrap_or_else(|| "The account".into());
            a.client()?.change_account(&id, change)?;
            a.load()?;
            Ok(Some(match change {
                AccountChange::TurnOff => format!("{who} is turned off and signed out everywhere."),
                AccountChange::TurnOn => format!("{who} is turned on."),
                AccountChange::MakeAdmin => format!("{who} is now an admin."),
                AccountChange::RemoveAdmin => format!("{who} is no longer an admin."),
            }))
        });
    }

    /// The made-up password was passed on.
    pub fn clear_made_up(&self) {
        self.view.lock().unwrap().made_up = None;
        (self.changed)();
    }
}

fn nobody_there(addresses: &[SocketAddr]) -> String {
    let place = addresses.first().map(|a| format!(" at {}", localserver::shown(*a))).unwrap_or_default();
    let mac = if cfg!(target_os = "macos") { " On this Mac, also check System Settings → Privacy & Security → Local Network." } else { "" };
    format!("Church Show found no sync server{place}. Check the address, and that Local Connections are on in the server's settings.{mac}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::Via;
    use crate::standin::StandIn;
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    /// A computer's settings folder, and what it saved as its server.
    struct Computer {
        dir: PathBuf,
        saved: Arc<Mutex<Option<String>>>,
    }

    impl Computer {
        fn new() -> Computer {
            let dir = std::env::temp_dir().join(format!("church-show-account-{}", churchshow::doc::new_id()));
            std::fs::create_dir(&dir).unwrap();
            Computer { dir, saved: Arc::default() }
        }

        /// Church Show starts.
        fn start(&self) -> Arc<Account> {
            let saved = self.saved.clone();
            let connection = Connection::new(self.dir.join("servers.json"), Arc::default());
            let before = saved.lock().unwrap().clone();
            let a = Account::new(before, None, "Laptop".into(), connection, move |s| *saved.lock().unwrap() = s.map(|s| s.saved().to_string()), || {});
            idle(&a);
            a
        }
    }

    impl Drop for Computer {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(Path::new(&self.dir));
        }
    }

    fn idle(a: &Account) -> View {
        let start = Instant::now();
        while a.view().busy.is_some() {
            assert!(start.elapsed() < Duration::from_secs(60), "still {:?}", a.view().busy);
            std::thread::sleep(Duration::from_millis(5));
        }
        a.view()
    }

    fn connect(a: &Arc<Account>, address: impl ToString) -> View {
        a.connect(address.to_string());
        idle(a)
    }

    fn sign_in(a: &Arc<Account>) -> View {
        a.sign_in("me@example.org".into(), "password".into());
        idle(a)
    }

    #[test]
    fn the_code_is_compared_before_anything_is_sent() {
        let (computer, server) = (Computer::new(), StandIn::new());
        let a = computer.start();
        let v = connect(&a, server.local());
        let check = v.check.expect("a code to compare");
        assert_eq!((check.code, check.met.title.as_str(), check.changed), (server.key.code(), "Grace Church", false));
        assert_eq!((v.server, v.error), (None, None));
        // Not even by trying to sign in.
        assert_eq!(sign_in(&a).error.as_deref(), Some("Add your sync server first."));
        assert_eq!(server.seen(), ["local GET /v1/hello"]);

        a.forget_check();
        assert_eq!(a.view().check, None);
        assert!(!computer.dir.join("servers.json").exists(), "nothing is kept without a yes");

        connect(&a, server.local());
        a.code_matches();
        let v = idle(&a);
        assert_eq!((v.shown.title.as_str(), v.shown.address), ("Grace Church", server.local().to_string()));
        let v = sign_in(&a);
        assert!(v.signed_in, "{:?}", v.error);
        assert_eq!(server.count("web "), 0);
        let name = format!("local:{}", server.id.as_str());
        assert_eq!(computer.saved.lock().unwrap().as_deref(), Some(name.as_str()));
        assert!(ServerName::typed(&name).is_err(), "0.90.7 reads this as no server");

        // The next start is still signed in, and signing in again needs no code.
        let a = computer.start();
        assert!(a.view().signed_in);
        a.sign_out();
        idle(&a);
        a.remove_server();
        assert_eq!(connect(&a, server.local()).check, None);
        assert_eq!(a.view().server.unwrap().saved(), name);
    }

    #[test]
    fn a_known_server_with_another_key_is_asked_about_again() {
        let (computer, server) = (Computer::new(), StandIn::new());
        let a = computer.start();
        connect(&a, server.local());
        a.code_matches();
        idle(&a);
        let name = a.view().server;
        a.remove_server();

        let rebuilt = server.rebuilt();
        let check = connect(&a, rebuilt.local()).check.expect("a code to compare");
        assert!(check.changed);
        assert_eq!(check.code, rebuilt.key.code());
        assert_eq!(rebuilt.seen(), ["local GET /v1/hello"]);
        // Saying no leaves the key this computer knew.
        a.forget_check();
        assert_eq!(connect(&a, server.local()).check, None);
        a.remove_server();
        // After a yes it's the same server, under the same name.
        connect(&a, rebuilt.local());
        a.code_matches();
        assert_eq!(idle(&a).server, name);
        assert!(sign_in(&a).signed_in);
    }

    /// Two churches can both have a server at 192.168.1.20.
    #[test]
    fn two_servers_at_one_address_are_never_mixed_up() {
        let (computer, first, second) = (Computer::new(), StandIn::new(), StandIn::new());
        let a = computer.start();
        connect(&a, first.local());
        a.code_matches();
        idle(&a);
        assert!(sign_in(&a).signed_in);
        let name = a.view().server.unwrap();

        // The laptop visits the other church.
        first.close_local();
        second.move_local_to(first.local());
        a.refresh();
        assert!(idle(&a).error.is_some());
        assert!(a.view().signed_in, "still signed in to the first");
        assert!(second.seen().is_empty(), "{:?}", second.seen());

        a.sign_out();
        idle(&a);
        a.remove_server();
        let check = connect(&a, second.local()).check.expect("a code to compare");
        assert!(!check.changed, "another server, not a changed one");
        a.code_matches();
        assert_ne!(idle(&a).server.unwrap(), name);
        assert!(sign_in(&a).signed_in);
        assert_eq!(crate::keychain::get(&name), None, "signed out of the first");
    }

    #[test]
    fn an_address_without_a_server_says_what_to_check() {
        let (computer, server) = (Computer::new(), StandIn::new());
        server.close_local();
        let error = connect(&computer.start(), server.local()).error.unwrap();
        assert!(error.starts_with(&format!("Church Show found no sync server at {}. Check the address", server.local())), "{error}");
    }

    /// Waits until the server is reached this way.
    fn until(a: &Account, via: Via) -> View {
        let start = Instant::now();
        while a.view().shown.via != via {
            assert!(start.elapsed() < Duration::from_secs(60), "{:?}", a.view().shown);
            std::thread::sleep(Duration::from_millis(5));
        }
        a.view()
    }

    fn reload(a: &Arc<Account>) -> View {
        a.refresh();
        idle(a)
    }

    /// A computer that's signed in through the Web Address, as every one is before 0.91.0.
    fn signed_in_on_the_web(server: &StandIn) -> (Computer, Arc<Account>) {
        let computer = Computer::new();
        let a = computer.start();
        assert_eq!(connect(&a, server.web()).error, None);
        assert!(sign_in(&a).signed_in);
        (computer, a)
    }

    #[test]
    fn a_signed_in_computer_learns_the_local_address_and_switches_both_ways() {
        let server = StandIn::new();
        let (computer, a) = signed_in_on_the_web(&server);
        let v = until(&a, Via::Network);
        assert_eq!((v.check, v.shown.address, v.shown.title.as_str()), (None, server.local().to_string(), "Grace Church"));
        assert_eq!(v.server.as_ref().unwrap().saved(), server.web(), "saved state stays where it was");
        assert!(crate::keychain::get(v.server.as_ref().unwrap()).is_some());

        // Home: the next request can't connect, so the Web Address is used from then on.
        server.close_local();
        reload(&a);
        until(&a, Via::Internet);
        assert_eq!(reload(&a).error, None);
        // Back at church.
        server.open_local();
        a.look_now();
        until(&a, Via::Network);
        // The next start asks nothing over the internet when the server is in the room.
        drop(a);
        let before = server.count("web ");
        let a = computer.start();
        assert!(a.view().signed_in);
        assert_eq!(a.view().shown.via, Via::Network);
        assert_eq!(server.count("web "), before);
    }

    #[test]
    fn a_server_first_met_on_the_network_is_found_at_its_web_address() {
        let (computer, server) = (Computer::new(), StandIn::new());
        server.about(|about| about["web_address"] = "https://sync.example.org".into());
        let a = computer.start();
        connect(&a, server.local());
        a.code_matches();
        idle(&a);
        assert!(sign_in(&a).signed_in);
        let kept = std::fs::read_to_string(computer.dir.join("servers.json")).unwrap();
        assert!(kept.contains(r#""web": "https://sync.example.org""#), "{kept}");

        // Without a Web Address in reach, the computer says so and stays signed in.
        a.sign_out();
        idle(&a);
        drop(a);
        std::thread::sleep(TICK * 2);
        std::fs::write(computer.dir.join("servers.json"), kept.replace("https://sync.example.org", &server.web())).unwrap();
        server.about(|_| {});
        let a = computer.start();
        assert!(sign_in(&a).signed_in);
        let name = a.view().server;
        server.close_local();
        reload(&a);
        until(&a, Via::Internet);
        assert_eq!(reload(&a).error, None);
        assert_eq!(a.view().server, name);
    }

    #[test]
    fn without_a_web_address_the_computer_waits_for_the_server() {
        let (computer, server) = (Computer::new(), StandIn::new());
        let a = computer.start();
        connect(&a, server.local());
        a.code_matches();
        idle(&a);
        assert!(sign_in(&a).signed_in);
        server.close_local();
        reload(&a);
        until(&a, Via::Nothing);
        let v = reload(&a);
        assert!(v.signed_in && v.error.unwrap().contains("Your work is safe on this computer"));
        // The server comes back at another address: its announcement says where.
        server.move_local_to("127.0.0.1:0".parse().unwrap());
        let hello = serde_json::json!({ "app": "ChurchShowSync", "v": 1, "id": server.id, "name": "Grace Church", "port": server.local().port() });
        a.connection.nearby.packet(hello.to_string().as_bytes(), "127.0.0.1:5000".parse().unwrap());
        assert_eq!(until(&a, Via::Network).shown.address, server.local().to_string());
        assert_eq!(reload(&a).error, None);
    }

    #[test]
    fn signing_in_the_other_way_uses_the_same_name() {
        let server = StandIn::new();
        // First on the network, then through the Web Address.
        let computer = Computer::new();
        let a = computer.start();
        connect(&a, server.local());
        a.code_matches();
        idle(&a);
        sign_in(&a);
        let name = a.view().server.unwrap();
        assert_eq!(name.web(), None);
        a.sign_out();
        idle(&a);
        a.remove_server();
        connect(&a, server.web());
        assert!(sign_in(&a).signed_in);
        assert_eq!(a.view().server, Some(name));
        // First through the Web Address, then on the network, without a code: the key is known.
        let (_computer, a) = signed_in_on_the_web(&server);
        let name = a.view().server;
        a.sign_out();
        idle(&a);
        a.remove_server();
        assert_eq!(connect(&a, server.local()).check, None);
        assert!(sign_in(&a).signed_in);
        assert_eq!(a.view().server, name);
    }

    #[test]
    fn an_older_server_is_used_as_before() {
        let server = StandIn::new();
        server.older();
        let (_computer, a) = signed_in_on_the_web(&server);
        assert_eq!(reload(&a).error, None);
        std::thread::sleep(TICK * 10);
        assert_eq!(a.view().shown, Shown { title: server.web(), address: server.web(), via: Via::Internet, changed: false });
        assert_eq!(server.count("local "), 0);
        assert!(server.count("/v1/server") <= 2, "at the sign-in, and once after it: {:?}", server.seen());
    }

    /// The server was set up again from a backup: the same ID, another key.
    #[test]
    fn a_changed_key_stops_the_local_connection_until_a_person_compares_it() {
        let server = StandIn::new();
        let (_computer, a) = signed_in_on_the_web(&server);
        until(&a, Via::Network);
        let name = a.view().server;
        let rebuilt = server.rebuilt();
        server.close_local();
        rebuilt.move_local_to(server.local());
        a.look_now();
        let start = Instant::now();
        while !a.view().shown.changed {
            assert!(start.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(a.view().shown.via, Via::Internet);
        assert_eq!(reload(&a).error, None, "it keeps working through the Web Address");
        assert_eq!(rebuilt.seen().len(), rebuilt.count("GET /v1/hello"), "{:?}", rebuilt.seen());

        a.check_again();
        let check = idle(&a).check.expect("a code to compare");
        assert_eq!((check.code, check.changed), (rebuilt.key.code(), true));
        a.code_matches();
        idle(&a);
        let v = until(&a, Via::Network);
        assert!(!v.shown.changed);
        assert_eq!((v.server, reload(&a).error), (name, None));
        assert!(rebuilt.count("GET /v1/me") > 0);
    }

    #[test]
    fn another_churchs_server_at_the_same_address_is_ignored() {
        let (server, other) = (StandIn::new(), StandIn::new());
        let (_computer, a) = signed_in_on_the_web(&server);
        until(&a, Via::Network);
        server.close_local();
        other.move_local_to(server.local());
        reload(&a);
        let v = until(&a, Via::Internet);
        assert!(!v.shown.changed, "it isn't this server, so there's nothing to warn about");
        assert_eq!(other.seen().len(), other.count("GET /v1/hello"));
    }

    #[test]
    fn a_server_that_isnt_right_is_not_asked_again_and_again() {
        let server = StandIn::new();
        let (_computer, a) = signed_in_on_the_web(&server);
        until(&a, Via::Network);
        let rebuilt = server.rebuilt();
        server.close_local();
        rebuilt.move_local_to(server.local());
        server.close_web();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            a.connection.wake.ask(Asked::Soon);
            std::thread::sleep(Duration::from_millis(2));
        }
        // After 50 ms, then twice as long each time.
        assert!((1..=8).contains(&rebuilt.seen().len()), "{}", rebuilt.seen().len());
    }

    /// A request that's running stays on its way, and the next one takes the new way.
    #[test]
    fn an_upload_that_changes_ways_sends_the_file_once() {
        let file = std::env::temp_dir().join(format!("church-show-upload-{}", churchshow::doc::new_id()));
        std::fs::write(&file, "hello").unwrap();
        for (when, put) in [("local HEAD", "web PUT"), ("local PUT", "local PUT")] {
            let server = Arc::new(StandIn::new());
            let (_computer, a) = signed_in_on_the_web(&server);
            until(&a, Via::Network);
            let (s, acct) = (Arc::downgrade(&server), a.clone());
            server.on_request(move |what| {
                if what.starts_with(when) {
                    s.upgrade().unwrap().close_local();
                    acct.look_now();
                    until(&acct, Via::Internet);
                }
            });
            let client = a.staying_client().unwrap();
            client.upload(&file, "abc", 5, Arc::new(|_| {})).unwrap();
            assert_eq!(server.seen().iter().filter(|s| s.contains(" PUT ")).collect::<Vec<_>>(), [&format!("{put} /v1/blobs/abc")]);
            let got = file.with_extension("got");
            assert!(client.download("abc", &got, 10, &|_, _| {}).is_err(), "it arrived whole, but \"abc\" isn't its real SHA-256");
            assert_eq!(server.seen().last().unwrap(), "web GET /v1/blobs/abc");
        }
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn app_updates_come_the_same_way() {
        let server = StandIn::new();
        let (_computer, a) = signed_in_on_the_web(&server);
        until(&a, Via::Network);
        let updates = a.connection.at(&format!("{}/", server.web())).expect("the server in use");
        let _ = updates.update_request(reqwest::Method::GET, "/v1/updates/churchshow/x", Duration::from_secs(5)).unwrap().send();
        assert_eq!(server.count("local GET /v1/updates/"), 1);
        assert!(a.connection.at("https://updates.example.org").is_none(), "another server's updates come from there");
    }
}
