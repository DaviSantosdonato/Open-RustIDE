//! Services reached with the person's own key, or running on this computer. All but Anthropic's
//! speak the protocol of OpenAI's chat completions.

#[derive(PartialEq, Eq, Debug)]
pub struct Service {
    pub id: &'static str,
    pub name: &'static str,
    /// Without the path of each call. Empty: the person tells it.
    pub url: &'static str,
    /// Where keys are made; for the ones of this computer, where the program is.
    pub page: &'static str,
    /// The variable its own tools read the key from.
    pub env: &'static str,
    /// Runs on this computer, with no key.
    pub local: bool,
}

const fn cloud(id: &'static str, name: &'static str, url: &'static str, page: &'static str, env: &'static str) -> Service {
    Service { id, name, url, page, env, local: false }
}

const fn local(id: &'static str, name: &'static str, url: &'static str, page: &'static str) -> Service {
    Service { id, name, url, page, env: "", local: true }
}

/// In the order the page shows them.
pub static SERVICES: [Service; 25] = [
    // The project's own, with an account: see `account`. Its address is asked of the settings.
    cloud(crate::account::ID, "Open World", "", "", ""),
    cloud("openrouter", "OpenRouter", "https://openrouter.ai/api/v1", "https://openrouter.ai/keys", "OPENROUTER_API_KEY"),
    cloud("anthropic", "Claude (Anthropic)", "https://api.anthropic.com/v1", "https://platform.claude.com/settings/keys", "ANTHROPIC_API_KEY"),
    cloud("openai", "GPT (OpenAI)", "https://api.openai.com/v1", "https://platform.openai.com/api-keys", "OPENAI_API_KEY"),
    cloud("gemini", "Gemini (Google)", "https://generativelanguage.googleapis.com/v1beta/openai", "https://aistudio.google.com/apikey", "GEMINI_API_KEY"),
    cloud("xai", "Grok (xAI)", "https://api.x.ai/v1", "https://console.x.ai", "XAI_API_KEY"),
    cloud("deepseek", "DeepSeek", "https://api.deepseek.com/v1", "https://platform.deepseek.com/api_keys", "DEEPSEEK_API_KEY"),
    cloud("mistral", "Mistral", "https://api.mistral.ai/v1", "https://console.mistral.ai/api-keys", "MISTRAL_API_KEY"),
    cloud(
        "qwen",
        "Qwen (Alibaba)",
        "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
        "https://modelstudio.console.alibabacloud.com",
        "DASHSCOPE_API_KEY",
    ),
    cloud("moonshot", "Kimi (Moonshot)", "https://api.moonshot.ai/v1", "https://platform.moonshot.ai/console/api-keys", "MOONSHOT_API_KEY"),
    cloud("zai", "GLM (Z.ai)", "https://api.z.ai/api/paas/v4", "https://z.ai/manage-apikey/apikey-list", "ZAI_API_KEY"),
    cloud("minimax", "MiniMax", "https://api.minimax.io/v1", "https://platform.minimax.io", "MINIMAX_API_KEY"),
    cloud("groq", "Groq", "https://api.groq.com/openai/v1", "https://console.groq.com/keys", "GROQ_API_KEY"),
    cloud("cerebras", "Cerebras", "https://api.cerebras.ai/v1", "https://cloud.cerebras.ai", "CEREBRAS_API_KEY"),
    cloud("together", "Together AI", "https://api.together.xyz/v1", "https://api.together.ai/settings/api-keys", "TOGETHER_API_KEY"),
    cloud("fireworks", "Fireworks", "https://api.fireworks.ai/inference/v1", "https://app.fireworks.ai/settings/users/api-keys", "FIREWORKS_API_KEY"),
    cloud("huggingface", "Hugging Face", "https://router.huggingface.co/v1", "https://huggingface.co/settings/tokens", "HF_TOKEN"),
    cloud("deepinfra", "DeepInfra", "https://api.deepinfra.com/v1/openai", "https://deepinfra.com/dash/api_keys", "DEEPINFRA_API_KEY"),
    cloud("sambanova", "SambaNova", "https://api.sambanova.ai/v1", "https://cloud.sambanova.ai/apis", "SAMBANOVA_API_KEY"),
    cloud("novita", "Novita", "https://api.novita.ai/openai/v1", "https://novita.ai/settings/key-management", "NOVITA_API_KEY"),
    cloud("vercel", "Vercel AI Gateway", "https://ai-gateway.vercel.sh/v1", "https://vercel.com/ai-gateway", "AI_GATEWAY_API_KEY"),
    // The project's own.
    local(crate::open_llms::ID, "Open-LLMs", "http://127.0.0.1:11435/v1", "https://open-world-lab.vercel.app/open-llms.html"),
    local("ollama", "Ollama", "http://localhost:11434/v1", "https://ollama.com/download"),
    local("lmstudio", "LM Studio", "http://localhost:1234/v1", "https://lmstudio.ai/download"),
    cloud("custom", "", "", "", ""),
];

pub fn service(id: &str) -> Option<&'static Service> {
    SERVICES.iter().find(|s| s.id == id)
}

/// A key only leaves this computer encrypted.
pub fn safe_url(url: &str) -> bool {
    let u = url.trim();
    if let Some(rest) = u.strip_prefix("https://") {
        return !rest.is_empty() && !rest.starts_with('/');
    }
    let Some(rest) = u.strip_prefix("http://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let name = if let Some(v6) = host.strip_prefix("[::1]") {
        v6.strip_prefix(':').map(|_| "localhost").unwrap_or(if v6.is_empty() { "localhost" } else { "" })
    } else {
        host.split(':').next().unwrap_or("")
    };
    !host.contains('@') && matches!(name, "localhost" | "127.0.0.1")
}

/// A key that does not show up in logs.
#[derive(Clone, Default, PartialEq)]
pub struct Key(pub String);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() { "Key(none)" } else { "Key(***)" })
    }
}

/// Keys live in the system's own vault: Credential Manager, Keychain or Secret Service.
pub mod keys {
    use super::{Key, Service};
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// Stands in for the vault, so tests never touch the person's.
    static MEMORY: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

    fn memory<T>(f: impl FnOnce(&mut HashMap<String, String>) -> T) -> Option<T> {
        MEMORY.lock().unwrap_or_else(|e| e.into_inner()).as_mut().map(f)
    }

    /// From here on keys are kept in this process only, for tests.
    pub fn only_in_memory() {
        *MEMORY.lock().unwrap_or_else(|e| e.into_inner()) = Some(HashMap::new());
    }

    /// Where a key comes from.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum From {
        Vault,
        /// The variable of the service.
        Env,
    }

    fn entry(s: &Service) -> Result<keyring::Entry, String> {
        keyring::Entry::new("Open RustIDE", s.id).map_err(|e| e.to_string())
    }

    /// The vaults of some systems take only short texts, so a secret goes in parts.
    const PART: usize = 600;

    fn raw(name: &str) -> Result<Option<String>, String> {
        if let Some(v) = memory(|m| m.get(name).cloned()) {
            return Ok(v);
        }
        match keyring::Entry::new("Open RustIDE", name).and_then(|e| e.get_password()) {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn raw_set(name: &str, value: Option<&str>) -> Result<(), String> {
        let kept = memory(|m| match value {
            Some(v) => m.insert(name.into(), v.into()),
            None => m.remove(name),
        });
        if kept.is_some() {
            return Ok(());
        }
        let e = keyring::Entry::new("Open RustIDE", name).map_err(|e| e.to_string())?;
        match value.map(|v| e.set_password(v)).unwrap_or_else(|| e.delete_credential()) {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn part(ext: &str, key: &str, n: usize) -> String {
        format!("ext:{}:{key}#{n}", ext.to_lowercase())
    }

    /// A secret an extension keeps. The first part starts with how many there are.
    pub fn secret(ext: &str, key: &str) -> Result<Option<String>, String> {
        let Some(first) = raw(&part(ext, key, 0))? else { return Ok(None) };
        let Some((n, text)) = first.split_once(':') else { return Ok(None) };
        let mut out = text.to_string();
        for i in 1..n.parse().unwrap_or(1) {
            match raw(&part(ext, key, i))? {
                Some(p) => out.push_str(&p),
                None => return Ok(None),
            }
        }
        Ok(Some(out))
    }

    /// Keeps a secret of an extension, or forgets it.
    pub fn set_secret(ext: &str, key: &str, value: Option<&str>) -> Result<(), String> {
        let old: usize = raw(&part(ext, key, 0))?.and_then(|f| f.split_once(':')?.0.parse().ok()).unwrap_or(0);
        let chars: Vec<char> = value.unwrap_or("").chars().collect();
        let mut parts: Vec<String> = chars.chunks(PART).map(|c| c.iter().collect()).collect();
        if value.is_some() {
            if parts.is_empty() {
                parts.push(String::new());
            }
            parts[0] = format!("{}:{}", parts.len(), parts[0]);
        }
        // The first part goes last: half a secret is never taken for a whole one.
        for (i, p) in parts.iter().enumerate().rev() {
            raw_set(&part(ext, key, i), Some(p))?;
        }
        for i in parts.len()..old {
            raw_set(&part(ext, key, i), None)?;
        }
        let mut names = secret_names(ext)?;
        let known = names.iter().any(|n| n == key);
        if known != value.is_some() {
            names.retain(|n| n != key);
            names.extend(value.map(|_| key.to_string()));
            let list = names.join("\n");
            raw_set(&part(ext, "", 0), Some(&list).filter(|l| !l.is_empty()).map(|l| l.as_str()))?;
        }
        Ok(())
    }

    /// The names of the secrets of an extension.
    pub fn secret_names(ext: &str) -> Result<Vec<String>, String> {
        Ok(raw(&part(ext, "", 0))?.unwrap_or_default().lines().map(String::from).collect())
    }

    /// The key kept here, or the one in the variable the service's own tools use. The vault may
    /// ask the person to open it: not to be called where the window waits.
    pub fn find(s: &Service) -> Option<(Key, From)> {
        if s.local {
            return None;
        }
        let good = |k: String| Some(k.trim().to_string()).filter(|k| !k.is_empty());
        let (kept, tests) = match memory(|m| m.get(s.id).cloned()) {
            Some(k) => (k, true),
            None => (entry(s).ok().and_then(|e| e.get_password().ok()), false),
        };
        let own = || if s.env.is_empty() || tests { None } else { std::env::var(s.env).ok() };
        kept.and_then(good).map(|k| (Key(k), From::Vault)).or_else(|| own().and_then(good).map(|k| (Key(k), From::Env)))
    }

    pub fn set(s: &'static Service, key: &str) -> Result<(), String> {
        if memory(|m| m.insert(s.id.into(), key.trim().into())).is_some() {
            return Ok(());
        }
        entry(s)?.set_password(key.trim()).map_err(|e| e.to_string())
    }

    pub fn remove(s: &Service) -> Result<(), String> {
        if memory(|m| m.remove(s.id)).is_some() {
            return Ok(());
        }
        match entry(s)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_sound() {
        for (i, s) in SERVICES.iter().enumerate() {
            assert!(SERVICES[..i].iter().all(|o| o.id != s.id), "{} twice", s.id);
            assert!(s.url.is_empty() || (safe_url(s.url) && !s.url.ends_with('/')), "{}", s.id);
            assert!(crate::Provider::from_id(s.id) == Some(crate::Provider::Api(s)));
        }
    }

    #[test]
    fn keys_only_travel_encrypted() {
        for ok in ["https://a.com/v1", "http://localhost:8080/v1", "http://127.0.0.1", "http://[::1]:9/v1"] {
            assert!(safe_url(ok), "{ok}");
        }
        for bad in ["http://a.com/v1", "http://localhost.a.com", "http://localhost@a.com", "http://127.0.0.1.a.com", "ftp://a", "https://", ""] {
            assert!(!safe_url(bad), "{bad}");
        }
        assert_eq!(format!("{:?}", Key("sk-1".into())), "Key(***)");
    }

    /// Writes to the real vault of this system and cleans up: `-- --ignored the_vault`.
    #[test]
    #[ignore]
    fn the_vault_keeps_a_key() {
        static S: Service = cloud("teste-do-cofre", "", "", "", "");
        keys::set(&S, " abc\n").unwrap();
        assert_eq!(keys::find(&S), Some((Key("abc".into()), keys::From::Vault)));
        keys::remove(&S).unwrap();
        assert_eq!(keys::find(&S), None);
        keys::remove(&S).unwrap();
    }

    /// Asks each service for its models with a key that is not one: `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn every_service_says_a_bad_key_is_bad() {
        let all: Vec<_> = SERVICES
            .iter()
            .filter(|s| !s.local && !s.url.is_empty())
            .map(|s| std::thread::spawn(move || (s.id, crate::models(s, "", &Key("invalid".into())))))
            .collect();
        for t in all {
            let (id, r) = t.join().unwrap();
            println!("{id}: {:?}", r.map(|l| l.len()));
        }
    }
}
