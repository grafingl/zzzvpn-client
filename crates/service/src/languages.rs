//! Use only the Windows International cmdlets. The script is constant,
//! the input is JSON on a private stdin, and arguments never include user data.
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{SystemInformation::GetSystemDirectoryW, Threading::CREATE_NO_WINDOW};
use zzzvpn_core::device::{
    Field,
    journal::{Key, Observation, Write as Patch},
    locale_tag,
    report::{Issue, Plan, ResultCode},
};
const SCRIPT: &str = r#"
$ErrorActionPreference='Stop'
$WarningPreference='SilentlyContinue'
$ProgressPreference='SilentlyContinue'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
Import-Module -Name (Join-Path $PSHOME 'Modules\International\International.psd1') -ErrorAction Stop
$q=ConvertFrom-Json -InputObject ([Console]::In.ReadToEnd())
function Read-Preferences {
    $l=International\Get-WinUserLanguageList
    $o=International\Get-WinUILanguageOverride
    $i=International\Get-WinDefaultInputMethodOverride
    $independent=$false
    try { $independent=[bool](International\Get-WinCultureFromLanguageListOptOut) } catch { $independent=$false }
    $tags=@($l|ForEach-Object {$_.LanguageTag})
    $layouts=@($l|ForEach-Object {$_.LanguageTag+'='+($_.InputMethodTips -join ',')}|Sort-Object)
    $default=if($null -ne $i){[string]$i.InputMethodTip}else{''}
    $installed=@(Get-ChildItem -LiteralPath 'Registry::HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\MUI\UILanguages' -ErrorAction SilentlyContinue|ForEach-Object {$_.PSChildName})
    [ordered]@{
        tags=($tags -join ',')
        layouts=$layouts
        default_input=$default
        independent=$independent
        display=if($null -eq $o){''}else{[string]$o.Name}
        current=[Globalization.CultureInfo]::CurrentUICulture.Name
        installed=$installed
    }
}
$s=Read-Preferences
if($q.change_display){
    if($q.old_display -cne $s.display){throw 'display-changed'}
    if($q.display){
        if($s.installed -notcontains $q.display){throw 'not-installed'}
        International\Set-WinUILanguageOverride -Language $q.display
    }else{International\Set-WinUILanguageOverride}
}
if($q.change_tags){
    if($q.old_tags -cne $s.tags){throw 'languages-changed'}
    $old=International\Get-WinUserLanguageList
    $next=International\Get-WinUserLanguageList
    $next.Clear()
    foreach($tag in $q.tags.Split(',')){
        $item=@($old|Where-Object {$_.LanguageTag -ieq $tag})
        if($item.Count -ne 1){throw 'not-installed'}
        $next.Add($item[0])
    }
    if($next.Count -ne $old.Count -or (($next.LanguageTag|Sort-Object) -join ',') -ine (($old.LanguageTag|Sort-Object) -join ',')){throw 'layout-change'}
    if(!$s.default_input -and $old[0].LanguageTag -ine $next[0].LanguageTag){throw 'default-input'}
    International\Set-WinUserLanguageList -LanguageList $next -Force
    $after=Read-Preferences
    if(($s.layouts -join '|') -cne ($after.layouts -join '|') -or $s.default_input -ne $after.default_input){
        International\Set-WinUserLanguageList -LanguageList $old -Force
        throw 'keyboard-validation'
    }
}
Read-Preferences|ConvertTo-Json -Compress -Depth 3
"#;
#[derive(Serialize, Default)]
struct Request {
    change_display: bool,
    old_display: String,
    display: String,
    change_tags: bool,
    old_tags: String,
    tags: String,
}
#[derive(Deserialize)]
struct Languages {
    tags: String,
    layouts: Vec<String>,
    default_input: String,
    display: String,
    current: String,
    independent: bool,
    installed: Vec<String>,
}
fn run(req: &Request) -> io::Result<Languages> {
    let mut system = [0u16; 512];
    let len = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) } as usize;
    if len == 0 || len >= system.len() {
        return Err(io::ErrorKind::NotFound.into());
    }
    let path = std::path::PathBuf::from(String::from_utf16_lossy(&system[..len]))
        .join(r"WindowsPowerShell\v1.0\powershell.exe");
    let mut child = Command::new(path)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    if let Some(mut input) = child.stdin.take() {
        input.write_all(&serde_json::to_vec(req)?)?;
    }
    let until = Instant::now() + Duration::from_secs(8);
    while child.try_wait()?.is_none() {
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let result = child.wait_with_output()?;
    if !result.status.success() || result.stdout.len() > 16384 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(serde_json::from_slice(&result.stdout)?)
}
fn order(current: &Languages, requested: &str, explicit_ui: bool) -> Result<String, Issue> {
    let mut remaining = current.tags.split(',').collect::<Vec<_>>();
    let mut desired = Vec::new();
    for lang in requested.split(',') {
        let Some(i) = remaining.iter().position(|v| v.eq_ignore_ascii_case(lang)) else {
            return Err(Issue::new(
                ResultCode::Unsupported,
                "Языка нет в текущем списке. Добавьте его вручную в настройках Windows.",
            ));
        };
        desired.push(remaining.remove(i));
    }
    desired.extend(remaining);
    if !current.tags.split(',').next().is_some_and(|s| Some(&s) == desired.first()) {
        if current.default_input.is_empty() {
            return Err(Issue::new(
                ResultCode::Denied,
                "Смена первого языка может изменить ввод. Сначала закрепите способ ввода в Windows.",
            ));
        }
        if current.display.is_empty() && !explicit_ui {
            return Err(Issue::new(
                ResultCode::Denied,
                "Язык интерфейса зависит от первого языка. Выберите язык интерфейса отдельно.",
            ));
        }
    }
    Ok(desired.join(","))
}
pub fn inspect(plan: &Plan, obs: &mut Observation) {
    let Ok(data) = run(&Request::default()) else {
        for f in [Field::Preferred, Field::Display] {
            if plan.values.contains_key(&f) {
                obs.issues.insert(
                    f,
                    Issue::new(ResultCode::Denied, "Не удалось прочитать модуль International текущего сеанса."),
                );
            }
        }
        return;
    };
    obs.values.insert(Key::Languages, data.tags.clone());
    obs.values.insert(Key::Display, data.display.clone());
    obs.display_language = Some(data.current.clone());
    obs.keyboards = Some(data.layouts.clone());
    if let Some(want) = plan.values.get(&Field::Display) {
        if !data.independent
            && !data.current.eq_ignore_ascii_case(want)
            && data.installed.iter().any(|tag| tag.eq_ignore_ascii_case(want))
        {
            obs.issues.insert(Field::Display,Issue::new(ResultCode::Denied,"Форматы следуют за языком интерфейса или зависимость неизвестна. Выберите отдельный региональный формат Windows. Язык сохранён."));
        } else if let Some(installed) = data.installed.iter().find(|tag| tag.eq_ignore_ascii_case(want)) {
            obs.desired.insert(Key::Display, installed.clone());
            if !data.current.eq_ignore_ascii_case(want) {
                obs.issues.insert(
                    Field::Display,
                    Issue::new(
                        ResultCode::Restart,
                        "Нужен новый вход в Windows. При отключении до входа отложенный выбор отменяется.",
                    ),
                );
            }
        } else {
            obs.issues.insert(
                Field::Display,
                Issue::new(
                    ResultCode::Unsupported,
                    "Языковой пакет интерфейса не найден. Установка автоматически не выполняется.",
                ),
            );
        }
    }
    if let Some(want) = plan.values.get(&Field::Preferred) {
        match order(&data, want, obs.desired.contains_key(&Key::Display)) {
            Ok(target) => {
                obs.desired.insert(Key::Languages, target);
            }
            Err(issue) => {
                obs.issues.insert(Field::Preferred, issue);
            }
        }
    }
}
pub fn apply(writes: &[Patch]) -> io::Result<()> {
    let mut request = Request::default();
    for w in writes {
        match w.key {
            Key::Languages => {
                if !w.new_value.split(',').all(locale_tag) {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                request.change_tags = true;
                request.old_tags = w.expected.clone();
                request.tags = w.new_value.clone();
            }
            Key::Display => {
                if !w.new_value.is_empty() && !locale_tag(&w.new_value) {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                request.change_display = true;
                request.old_display = w.expected.clone();
                request.display = w.new_value.clone();
            }
            _ => (),
        }
    }
    if request.change_display || request.change_tags {
        run(&request)?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_reorders_existing_tags_and_respects_the_input_method() {
        let mut current = Languages {
            tags: "de-DE,fr-FR,ja-JP".into(),
            layouts: vec![],
            default_input: String::new(),
            display: "de-DE".into(),
            current: "de-DE".into(),
            independent: true,
            installed: vec![],
        };
        assert_eq!(order(&current, "fr-FR", false).unwrap_err().code, ResultCode::Denied);
        assert!(order(&current, "en-GB", false).is_err());
        current.default_input = "fixed".into();
        assert_eq!(order(&current, "fr-FR", false).unwrap(), "fr-FR,de-DE,ja-JP");
        current.display.clear();
        assert!(order(&current, "fr-FR", false).is_err());
    }
}
