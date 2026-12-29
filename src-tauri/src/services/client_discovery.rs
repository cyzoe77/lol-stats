use regex::Regex;

use super::error::{AppError, AppResult};
use super::models::ClientAuth;

const UX_PROCESS_NAME: &str = "LeagueClientUx.exe";

/// 仅为匹配的客户端查询启动参数。系统拒绝查询时，按未连接处理。
pub fn discover_clients() -> AppResult<Vec<ClientAuth>> {
    let pids = matching_process_ids(|name| name.eq_ignore_ascii_case(UX_PROCESS_NAME))?;
    if pids.is_empty() {
        return Err(AppError::ClientNotFound);
    }

    let mut clients = Vec::new();
    for pid in pids {
        if let Ok(line) = read_process_command_line(pid) {
            if let Some(auth) = parse_ux_command_line(&line, pid) {
                clients.push(auth);
            }
        }
    }
    if clients.is_empty() {
        return Err(AppError::ClientAuthNotFound);
    }
    Ok(clients)
}

/// 返回第一个可用客户端。国服通常只会有一个 League Client 实例。
pub fn discover_primary_client() -> AppResult<ClientAuth> {
    discover_clients()?
        .into_iter()
        .next()
        .ok_or(AppError::ClientAuthNotFound)
}

fn capture(regex: &Regex, text: &str) -> Option<String> {
    regex
        .captures(text)
        .and_then(|captures| captures.get(1))
        .map(|m| m.as_str().to_string())
}

/// 解析 LeagueClientUx.exe 命令行。
///
/// 正则字段参考 LeagueAkari 的 `src/main/utils/ux-cmd.ts`。`--app-pid` 理论上存在，
/// 但这里仍然接受外层枚举到的 pid 作为兜底。
pub fn parse_ux_command_line(command_line: &str, fallback_pid: u32) -> Option<ClientAuth> {
    let port_re = Regex::new(r"--app-port=([0-9]+)").ok()?;
    let auth_re = Regex::new(r"--remoting-auth-token=([A-Za-z0-9_-]+)").ok()?;
    let pid_re = Regex::new(r"--app-pid=([0-9]+)").ok()?;
    let region_re = Regex::new(r"--region=([A-Za-z0-9_-]+)").ok()?;
    let rso_re = Regex::new(r"--rso_platform_id=([A-Za-z0-9_-]+)").ok()?;
    let riot_port_re = Regex::new(r"--riotclient-app-port=([0-9]+)").ok()?;
    let riot_auth_re = Regex::new(r"--riotclient-auth-token=([A-Za-z0-9_-]+)").ok()?;

    let port = capture(&port_re, command_line)?.parse::<u16>().ok()?;
    let auth_token = capture(&auth_re, command_line)?;
    let pid = capture(&pid_re, command_line)
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(fallback_pid);

    Some(ClientAuth {
        port,
        pid,
        ux_pid: fallback_pid,
        auth_token,
        region: capture(&region_re, command_line).unwrap_or_default(),
        rso_platform_id: capture(&rso_re, command_line).unwrap_or_default(),
        riot_client_port: capture(&riot_port_re, command_line).and_then(|s| s.parse().ok()),
        riot_client_auth_token: capture(&riot_auth_re, command_line),
        source: "process-command-line".to_string(),
    })
}

#[cfg(target_os = "windows")]
pub(crate) use windows_processes::matching_process_ids;
#[cfg(target_os = "windows")]
use windows_processes::read_process_command_line;

#[cfg(not(target_os = "windows"))]
fn matching_process_ids(_: impl Fn(&str) -> bool) -> AppResult<Vec<u32>> {
    Err(AppError::Windows("当前仅支持 Windows 客户端".to_string()))
}

#[cfg(not(target_os = "windows"))]
fn read_process_command_line(_pid: u32) -> AppResult<String> {
    Err(AppError::Windows("当前仅支持 Windows 客户端".to_string()))
}

#[cfg(test)]
mod tests {
    use super::parse_ux_command_line;

    #[cfg(target_os = "windows")]
    #[test]
    fn limited_query_can_find_the_test_process() {
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_name().unwrap().to_string_lossy();
        let pids = super::matching_process_ids(|item| item.eq_ignore_ascii_case(&name)).unwrap();
        let pid = std::process::id();
        assert!(pids.contains(&pid));
        let line = super::read_process_command_line(pid).unwrap();
        assert!(line.to_lowercase().contains(&name.to_lowercase()));
    }

    #[test]
    fn keeps_the_ux_window_pid_separate_from_the_lcu_app_pid() {
        let command_line = concat!(
            "LeagueClientUx.exe --app-port=55091 ",
            "--remoting-auth-token=test_token ",
            "--app-pid=26192 --region=TENCENT --rso_platform_id=HN1"
        );

        let auth = parse_ux_command_line(command_line, 28716).expect("应解析客户端命令行");
        assert_eq!(auth.pid, 26192);
        assert_eq!(auth.ux_pid, 28716);
    }
}

#[cfg(target_os = "windows")]
mod windows_processes {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    use crate::services::error::{AppError, AppResult};

    const PROCESS_COMMAND_LINE_INFORMATION_CLASS: u32 = 60;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *mut u16,
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtQueryInformationProcess(
            process_handle: HANDLE,
            process_information_class: u32,
            process_information: *mut c_void,
            process_information_length: u32,
            return_length: *mut u32,
        ) -> i32;
    }

    struct ProcessHandle(HANDLE);

    impl Drop for ProcessHandle {
        fn drop(&mut self) {
            if self.0 != null_mut() {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    /// 截图和客户端发现只需进程名及 PID。枚举列表时不打开任何目标进程。
    pub(crate) fn matching_process_ids(matches: impl Fn(&str) -> bool) -> AppResult<Vec<u32>> {
        let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if raw == INVALID_HANDLE_VALUE {
            return Err(AppError::Windows(std::io::Error::last_os_error().to_string()));
        }
        let snapshot = ProcessHandle(raw);
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut pids = Vec::new();
        let mut found = unsafe { Process32FirstW(snapshot.0, &mut entry) };
        while found != 0 {
            let name = &entry.szExeFile;
            let len = name.iter().position(|&ch| ch == 0).unwrap_or(name.len());
            if matches(&String::from_utf16_lossy(&name[..len])) {
                pids.push(entry.th32ProcessID);
            }
            found = unsafe { Process32NextW(snapshot.0, &mut entry) };
        }
        Ok(pids)
    }

    pub(super) fn read_process_command_line(pid: u32) -> AppResult<String> {
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };

        if raw == null_mut() {
            return Err(AppError::Windows(format!(
                "OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION) 失败，pid={pid}，{}",
                std::io::Error::last_os_error()
            )));
        }

        let handle = ProcessHandle(raw);
        let mut buffer = vec![0u8; 8192];
        let mut returned = 0u32;
        let mut status = unsafe {
            NtQueryInformationProcess(
                handle.0,
                PROCESS_COMMAND_LINE_INFORMATION_CLASS,
                buffer.as_mut_ptr() as *mut c_void,
                buffer.len() as u32,
                &mut returned,
            )
        };

        if status != 0 {
            if returned as usize > buffer.len() {
                buffer.resize(returned as usize, 0);
                status = unsafe {
                    NtQueryInformationProcess(
                        handle.0,
                        PROCESS_COMMAND_LINE_INFORMATION_CLASS,
                        buffer.as_mut_ptr() as *mut c_void,
                        buffer.len() as u32,
                        &mut returned,
                    )
                };
            }

            if status != 0 {
                return Err(AppError::Windows(format!(
                    "NtQueryInformationProcess(ProcessCommandLineInformation) 失败，status=0x{:08x}",
                    status as u32
                )));
            }
        }

        if returned == 0 || returned as usize > buffer.len() {
            return Err(AppError::Windows(
                "ProcessCommandLineInformation 返回空缓冲区".to_string(),
            ));
        }

        read_command_line_from_local_buffer(&buffer[..returned as usize])
    }

    fn read_command_line_from_local_buffer(buffer: &[u8]) -> AppResult<String> {
        if buffer.len() < size_of::<UnicodeString>() {
            return Err(AppError::Windows(
                "ProcessCommandLineInformation 缓冲区过短".to_string(),
            ));
        }

        let unicode = unsafe { buffer.as_ptr().cast::<UnicodeString>().read_unaligned() };
        if unicode.length == 0 || unicode.buffer.is_null() {
            return Ok(String::new());
        }

        let start = buffer.as_ptr() as usize;
        let end = start + buffer.len();
        let text_start = unicode.buffer as usize;
        let text_end = text_start.saturating_add(unicode.length as usize);

        if text_start < start || text_end > end {
            return Err(AppError::Windows(
                "ProcessCommandLineInformation 返回了非本地缓冲区指针".to_string(),
            ));
        }

        let text = buffer[text_start - start..text_end - start]
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect::<Vec<_>>();
        Ok(String::from_utf16_lossy(&text))
    }
}
