use anyhow::{anyhow, Error, Result};
use serde::{Deserialize, Serialize};
use std::{
  fs,
  io::stdin,
  path::{Path, PathBuf},
};

#[cfg(all(unix, not(miri)))]
use std::os::unix::fs::PermissionsExt;

const DEFAULT_PORT: u16 = 8888;
const FILE_NAME: &str = "client.yml";
const CONFIG_DIR: &str = ".config";
const APP_CONFIG_DIR: &str = "sptune";
const TOKEN_CACHE_FILE: &str = ".spotify_token_cache.json";

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClientConfig {
  pub client_id: String,
  pub device_id: Option<String>,
  /// OAuth PKCE callback port (defaults to 8888), paired with `client_id`.
  pub port: Option<u16>,
  pub soloist_api_key: Option<String>,
  #[serde(skip)]
  pub encrypt_secrets: bool,
}

pub struct ConfigPaths {
  pub config_file_path: PathBuf,
  pub token_cache_path: PathBuf,
}

impl ClientConfig {
  pub fn new() -> ClientConfig {
    ClientConfig {
      client_id: "".to_string(),
      device_id: None,
      port: None,
      soloist_api_key: None,
      encrypt_secrets: false,
    }
  }

  pub fn get_redirect_uri(&self) -> String {
    format!("http://127.0.0.1:{}/callback", self.get_port())
  }

  pub fn get_port(&self) -> u16 {
    self.port.unwrap_or(DEFAULT_PORT)
  }

  pub fn get_or_build_paths(&self) -> Result<ConfigPaths> {
    match dirs::home_dir() {
      Some(home) => {
        let path = Path::new(&home);
        let home_config_dir = path.join(CONFIG_DIR);
        let app_config_dir = home_config_dir.join(APP_CONFIG_DIR);

        if !home_config_dir.exists() {
          fs::create_dir(&home_config_dir)?;
        }

        if !app_config_dir.exists() {
          fs::create_dir(&app_config_dir)?;
          #[cfg(all(unix, not(miri)))]
          {
            let _ = fs::set_permissions(&app_config_dir, fs::Permissions::from_mode(0o700));
          }
        }
        #[cfg(all(unix, not(miri)))]
        {
          if app_config_dir.exists() {
            let _ = fs::set_permissions(&app_config_dir, fs::Permissions::from_mode(0o700));
          }
        }

        let config_file_path = &app_config_dir.join(FILE_NAME);
        let token_cache_path = &app_config_dir.join(TOKEN_CACHE_FILE);
        if token_cache_path.exists() {
          crate::vault::lock_secret_file(token_cache_path);
        }
        if config_file_path.exists() {
          crate::vault::lock_secret_file(config_file_path);
        }

        let paths = ConfigPaths {
          config_file_path: config_file_path.to_path_buf(),
          token_cache_path: token_cache_path.to_path_buf(),
        };

        Ok(paths)
      }
      None => Err(anyhow!("No $HOME directory found for client config")),
    }
  }

  pub fn set_device_id(&mut self, device_id: String) -> Result<()> {
    let paths = self.get_or_build_paths()?;
    let config_string = crate::vault::read_secret_file(&paths.config_file_path, FILE_NAME)?;
    let mut config_yml: ClientConfig = serde_saphyr::from_str(&config_string)?;

    self.device_id = Some(device_id.clone());
    config_yml.device_id = Some(device_id);

    let new_config = serde_saphyr::to_string(&config_yml)?;
    crate::vault::write_secret_file(
      &paths.config_file_path,
      FILE_NAME,
      &new_config,
      self.encrypt_secrets,
    )?;
    Ok(())
  }

  /// Persist a Soloist API key alongside the existing client.yml fields.
  /// Assumes the file exists (load_config creates it on first run).
  pub fn save_soloist_api_key(&mut self, key: &str) -> Result<()> {
    let paths = self.get_or_build_paths()?;
    let config_string = crate::vault::read_secret_file(&paths.config_file_path, FILE_NAME)?;
    let mut config_yml: ClientConfig = serde_saphyr::from_str(&config_string)?;

    self.soloist_api_key = Some(key.to_string());
    config_yml.soloist_api_key = Some(key.to_string());

    let new_config = serde_saphyr::to_string(&config_yml)?;
    crate::vault::write_secret_file(
      &paths.config_file_path,
      FILE_NAME,
      &new_config,
      self.encrypt_secrets,
    )?;
    Ok(())
  }

  pub fn set_vault_mode(&self, enable_vault: bool) -> Result<usize> {
    let paths = self.get_or_build_paths()?;
    crate::vault::migrate_secret_files(
      &[
        (&paths.config_file_path, FILE_NAME),
        (&paths.token_cache_path, TOKEN_CACHE_FILE),
      ],
      enable_vault,
    )
  }

  pub fn load_config(&mut self) -> Result<()> {
    let paths = self.get_or_build_paths()?;
    if paths.config_file_path.exists() {
      self.encrypt_secrets = crate::vault::file_is_encrypted(&paths.config_file_path);
      let config_string = crate::vault::read_secret_file(&paths.config_file_path, FILE_NAME)?;
      let config_yml: ClientConfig = serde_saphyr::from_str(&config_string)?;

      self.client_id = config_yml.client_id;
      self.device_id = config_yml.device_id;
      self.port = config_yml.port;
      self.soloist_api_key = config_yml.soloist_api_key;

      Ok(())
    } else {
      println!(
        "Config will be saved to {}",
        paths.config_file_path.display()
      );

      println!("\nHow to get setup:\n");

      let instructions = [
        "Go to the Spotify dashboard - https://developer.spotify.com/dashboard/applications",
        "Click `Create a Client ID` and create an app",
        "Now click `Edit Settings`",
        &format!(
          "Add `http://127.0.0.1:{}/callback` to the Redirect URIs",
          DEFAULT_PORT
        ),
        "You are now ready to authenticate with Spotify!",
      ];

      for (number, item) in (1..).zip(instructions.iter()) {
        println!("  {}. {}", number, item);
      }

      let client_id = ClientConfig::get_client_key_from_input("Client ID")?;

      let mut port = String::new();
      println!("\nEnter port of redirect uri (default {}): ", DEFAULT_PORT);
      stdin().read_line(&mut port)?;
      let port = port.trim().parse::<u16>().unwrap_or(DEFAULT_PORT);

      let mut encrypt_input = String::new();
      println!("\nEncrypt local credentials at rest with OS keyring + XChaCha20-Poly1305? [y/N]: ");
      stdin().read_line(&mut encrypt_input)?;
      let mut encrypt = matches!(
        encrypt_input.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
      );
      if encrypt {
        if let Err(e) = crate::vault::ensure_keyring_ready() {
          eprintln!("OS keyring unavailable ({e}); falling back to 0600 plaintext storage.");
          encrypt = false;
        }
      }

      let config_yml = ClientConfig {
        client_id,
        device_id: None,
        port: Some(port),
        soloist_api_key: None,
        encrypt_secrets: encrypt,
      };

      let content_yml = serde_saphyr::to_string(&config_yml)?;
      crate::vault::write_secret_file(&paths.config_file_path, FILE_NAME, &content_yml, encrypt)?;

      self.client_id = config_yml.client_id.clone();
      self.device_id = config_yml.device_id.clone();
      self.port = config_yml.port;
      self.soloist_api_key = config_yml.soloist_api_key.clone();
      self.encrypt_secrets = encrypt;

      println!(
        "\nConfig saved. Make sure http://127.0.0.1:{}/callback is in your Spotify dashboard Redirect URIs.",
        self.get_port()
      );

      Ok(())
    }
  }

  fn get_client_key_from_input(type_label: &'static str) -> Result<String> {
    let mut client_key = String::new();
    const MAX_RETRIES: u8 = 5;
    let mut num_retries = 0;
    loop {
      println!("\nEnter your {}: ", type_label);
      stdin().read_line(&mut client_key)?;
      client_key = client_key.trim().to_string();
      match ClientConfig::validate_client_key(&client_key) {
        Ok(_) => return Ok(client_key),
        Err(error_string) => {
          println!("{}", error_string);
          client_key.clear();
          num_retries += 1;
          if num_retries == MAX_RETRIES {
            return Err(Error::from(std::io::Error::other(format!(
              "Maximum retries ({}) exceeded.",
              MAX_RETRIES
            ))));
          }
        }
      };
    }
  }

  fn validate_client_key(key: &str) -> Result<()> {
    const EXPECTED_LEN: usize = 32;
    if key.len() != EXPECTED_LEN {
      Err(Error::from(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        format!("invalid length: {} (must be {})", key.len(), EXPECTED_LEN,),
      )))
    } else if !key.chars().all(|c| c.is_ascii_hexdigit()) {
      Err(Error::from(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        "invalid character found (must be hex digits)",
      )))
    } else {
      Ok(())
    }
  }
}
