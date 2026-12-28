// Independent Win32 reader. No ZZZvpn code, service, network or writes to
// Windows preferences. Build with MinGW-w64 as documented in DEVICE.md.
#define UNICODE 1
#define _UNICODE 1
#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00
#endif
#include <windows.h>
#include <cstring>
#include <cstdint>
#include <cstdio>
#include <iomanip>
#include <iostream>
#include <sstream>
#include <string>
#include <string_view>
#include <vector>

using std::wstring;
static unsigned timeMessages, settingsMessages;
static std::string quoted(std::wstring_view value) {
    std::ostringstream stream;
    stream << '"';
    for (wchar_t c : value) {
        if (c == '"' || c == '\\') stream << '\\' << static_cast<char>(c);
        else if (c < 32 || c > 126) stream << "\\u" << std::hex << std::setw(4) << std::setfill('0') << unsigned(c);
        else stream << static_cast<char>(c);
    }
    stream << '"';
    return stream.str();
}
static std::string stamp(const SYSTEMTIME& s){
    char text[48]{};
    std::snprintf(text,sizeof(text),"\"%04u-%02u-%02uT%02u:%02u:%02u.%03u\"",
        unsigned(s.wYear),unsigned(s.wMonth),unsigned(s.wDay),unsigned(s.wHour),
        unsigned(s.wMinute),unsigned(s.wSecond),unsigned(s.wMilliseconds));
    return text;
}
static long offset(const SYSTEMTIME& utc,const SYSTEMTIME& local){
    FILETIME u{},l{};
    if (!SystemTimeToFileTime(&utc,&u) || !SystemTimeToFileTime(&local,&l)) return -9999;
    ULARGE_INTEGER a{},b{};
    a.LowPart=u.dwLowDateTime;a.HighPart=u.dwHighDateTime;
    b.LowPart=l.dwLowDateTime;b.HighPart=l.dwHighDateTime;
    return long((std::int64_t(b.QuadPart)-std::int64_t(a.QuadPart))/600000000LL);
}
static std::string languages() {
    ULONG count=0,length=0;
    GetUserPreferredUILanguages(MUI_LANGUAGE_NAME,&count,nullptr,&length);
    if(!length||length>32768) return "null";
    std::vector<wchar_t> buffer(length);
    if (!GetUserPreferredUILanguages(MUI_LANGUAGE_NAME,&count,buffer.data(),&length)) return "null";
    std::string list="[";
    for (const wchar_t *language=buffer.data();*language;language+=wcslen(language)+1) {
        if(list.size()>1) list+=',';
        list+=quoted(language);
    }
    return list+"]";
}
static std::string region(){
    using GeoName=int(WINAPI*)(wchar_t*,int);
    GeoName fn=nullptr;
    auto address=GetProcAddress(GetModuleHandleW(L"kernel32.dll"),"GetUserDefaultGeoName");
    static_assert(sizeof(address)==sizeof(fn));
    std::memcpy(&fn,&address,sizeof(fn));
    wchar_t result[32]{};
    return fn&&fn(result,32)>0?quoted(result):"null";
}
static void sample(const char* cause){
    SYSTEMTIME utc{},local{};
    DYNAMIC_TIME_ZONE_INFORMATION zone{};
    GetSystemTime(&utc);
    const bool ready=GetDynamicTimeZoneInformation(&zone)!=TIME_ZONE_ID_INVALID
        && SystemTimeToTzSpecificLocalTimeEx(&zone,&utc,&local);
    std::ostringstream s;
    s<<"{\"cause\":\""<<cause<<"\",\"pid\":"<<GetCurrentProcessId()
        <<",\"utc\":"<<stamp(utc)<<",\"local\":"<<(ready?stamp(local):"null")
        <<",\"zone\":"<<(ready?quoted(zone.TimeZoneKeyName):"null")
        <<",\"minutes\":"<<(ready?std::to_string(offset(utc,local)):"null")
        <<",\"dst_disabled\":"<<(ready?(zone.DynamicDaylightTimeDisabled?"true":"false"):"null");
    DWORD start=0,bytes=sizeof(start);
    const bool have=RegGetValueW(HKEY_LOCAL_MACHINE,L"SYSTEM\\CurrentControlSet\\Services\\tzautoupdate",
        L"Start",RRF_RT_REG_DWORD,nullptr,&start,&bytes)==ERROR_SUCCESS;
    s<<",\"auto_zone_start\":"<<(have?std::to_string(start):"null")<<",\"region\":"<<region()
        <<",\"preferred_ui\":"<<languages()<<",\"ui_lang_id\":"<<GetUserDefaultUILanguage()
        <<",\"layout_count\":"<<GetKeyboardLayoutList(0,nullptr);
    HKL current=GetKeyboardLayout(0);
    s<<",\"thread_input_lang\":"<<LOWORD(reinterpret_cast<ULONG_PTR>(current));
    const std::pair<const char*,LCTYPE> attrs[]={
        {"short_date",LOCALE_SSHORTDATE},{"long_date",LOCALE_SLONGDATE},
        {"time",LOCALE_STIMEFORMAT},{"short_time",LOCALE_SSHORTTIME},
        {"decimal",LOCALE_SDECIMAL},{"thousands",LOCALE_STHOUSAND},{"grouping",LOCALE_SGROUPING}
    };
    for(auto [key,what]:attrs){
        wchar_t value[256]{};
        const auto n=GetLocaleInfoEx(LOCALE_NAME_USER_DEFAULT,what,value,256);
        s<<",\""<<key<<"\":"<<(n>0?quoted(value):"null");
    }
    s<<",\"timechange\":"<<timeMessages<<",\"settingchange\":"<<settingsMessages<<"}";
    std::cout<<s.str()<<std::endl;
}
static LRESULT CALLBACK observe(HWND w,UINT msg,WPARAM wp,LPARAM lp) {
    if(msg==WM_TIMECHANGE) ++timeMessages;
    if(msg==WM_SETTINGCHANGE) ++settingsMessages;
    // Do not block a broadcasting application with synchronous reads.
    if(msg==WM_TIMECHANGE||msg==WM_SETTINGCHANGE){PostMessageW(w,WM_APP+1,0,0);return 0;}
    if(msg==WM_APP+1){sample("notification");return 0;}
    if(msg==WM_TIMER){sample("poll");return 0;}
    if(msg==WM_DESTROY){PostQuitMessage(0);return 0;}
    return DefWindowProcW(w,msg,wp,lp);
}
int main(int argc,char** argv){
    if(argc==2&&std::string_view(argv[1])=="--self-test"){
        const SYSTEMTIME a={2025,12,3,31,23,45,0,0},b={2026,1,4,1,5,15,0,0};
        if(offset(a,b)!=330||offset(b,a)!=-330||quoted(L"A\"\n\\")!="\"A\\\"\\u000a\\\\\"")return 2;
        std::cout<<"PASS synthetic dates, offset and JSON escaping. No settings queried.\n";
        return 0;
    }
    if(argc!=3||std::string_view(argv[1])!="--isolated-windows"||
       (std::string_view(argv[2])!="--once"&&std::string_view(argv[2])!="--watch")){
        std::cerr<<"Use only on the isolated Windows test bench. Options: --isolated-windows --once | --watch\n";
        return 1;
    }
    if(std::string_view(argv[2])=="--once"){sample("once");return 0;}
    WNDCLASSW type{};
    type.lpfnWndProc=observe;type.hInstance=GetModuleHandleW(nullptr);type.lpszClassName=L"ZZZvpnLabReadOnly";
    if(!RegisterClassW(&type))return 3;
    // Hidden top-level windows receive broadcasts. Message-only windows do not.
    HWND w=CreateWindowExW(0,type.lpszClassName,L"Observer",0,0,0,0,0,nullptr,nullptr,type.hInstance,nullptr);
    if(!w||!SetTimer(w,1,3000,nullptr))return 4;
    sample("start");
    MSG msg{};
    while(GetMessageW(&msg,nullptr,0,0)>0){TranslateMessage(&msg);DispatchMessageW(&msg);}
    return 0;
}
