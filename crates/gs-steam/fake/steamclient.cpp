// A stand-in for steamclient.so, built by the tests. The classes declare the methods in the
// order of the public Steam headers; only what the server calls does anything.
//
// A ticket "id:<n>" is taken as the player <n> and approved; "id:<n> wait" is taken without
// an approval; "deny:<n>:<reason>" is taken and then refused. Every other ticket is refused.
#ifdef _WIN32
#include <windows.h>
#define EXPORT extern "C" __declspec(dllexport)
#else
#include <dlfcn.h>
#define EXPORT extern "C"
#endif
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <string>
#include <vector>

namespace {

struct Message {
    int user;
    int callback;
    const uint8_t *param;
    int len;
};

std::vector<std::pair<int, std::string>> queue;
std::string current;
std::vector<std::string> outgoing;
bool logged_on = false;
bool secure_asked = false;

// CSteamID. MSVC returns a class from a member function through a pointer that follows `this`,
// whatever its size, and MinGW does not. The stand-in takes that pointer itself on Windows, so
// that either compiler builds what Steam's own library does.

std::string path(const char *suffix) {
#ifdef _WIN32
    HMODULE module = nullptr;
    char name[MAX_PATH] = "";
    GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS |
                           GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                       reinterpret_cast<const char *>(&queue), &module);
    GetModuleFileNameA(module, name, MAX_PATH);
    return std::string(name) + suffix;
#else
    Dl_info info;
    dladdr(reinterpret_cast<void *>(&queue), &info);
    return std::string(info.dli_fname) + suffix;
#endif
}

void note(const std::string &line) {
    if (FILE *f = fopen(path(".log").c_str(), "ab")) {
        fprintf(f, "%s\n", line.c_str());
        fclose(f);
    }
}

std::string num(uint64_t n) { return std::to_string(n); }

void push(int id, const void *data, size_t len) {
    queue.emplace_back(id, std::string(static_cast<const char *>(data), len));
}

void approve(uint64_t id) {
    uint64_t data[2] = {id, id};
    push(201, data, sizeof data);
}

void deny(uint64_t id, int32_t reason, const char *text) {
    uint8_t data[140] = {0};
    memcpy(data, &id, 8);
    memcpy(data + 8, &reason, 4);
    strncpy(reinterpret_cast<char *>(data + 12), text, 127);
    push(202, data, sizeof data);
}

void commands() {
    FILE *f = fopen(path(".cmd").c_str(), "r");
    if (!f) return;
    char line[256];
    while (fgets(line, sizeof line, f)) {
        unsigned long long id = 0;
        int n = 0, m = 0;
        char text[128] = "";
        if (sscanf(line, "approve %llu", &id) == 1) approve(id);
        else if (sscanf(line, "deny %llu %d %127[^\n]", &id, &n, text) >= 2) deny(id, n, text);
        else if (sscanf(line, "kick %llu %d", &id, &n) == 2) {
            uint8_t data[12];
            memcpy(data, &id, 8);
            memcpy(data + 8, &n, 4);
            push(203, data, sizeof data);
        } else if (sscanf(line, "logonfail %d", &n) == 1) {
            push(102, &n, 4);
        } else if (sscanf(line, "raw %d %d", &n, &m) == 2) {
            std::string junk(m > 0 ? m : 0, '\x5a');
            push(n, junk.data(), junk.size());
        }
    }
    fclose(f);
    remove(path(".cmd").c_str());
}

#define STUB(name) virtual void name() { note("unexpected " #name); abort(); }

class GameServer {
public:
    virtual bool InitGameServer(uint32_t ip, uint16_t game, uint16_t query, uint32_t flags,
                                uint32_t app, const char *version) {
        secure_asked = flags & 2;
        note("init " + num(ip) + " " + num(game) + " " + num(query) + " " + num(flags) + " " +
             num(app) + " " + version);
        return true;
    }
    virtual void SetProduct(const char *s) { note(std::string("product ") + s); }
    virtual void SetGameDescription(const char *s) { note(std::string("description ") + s); }
    virtual void SetModDir(const char *s) { note(std::string("moddir ") + s); }
    virtual void SetDedicatedServer(bool on) { note("dedicated " + num(on)); }
    STUB(LogOn)
    virtual void LogOnAnonymous() {
        note("logon");
        logged_on = true;
        push(101, "", 0);
        uint8_t secure = secure_asked;
        push(115, &secure, 1);
    }
    virtual void LogOff() {
        note("logoff");
        logged_on = false;
    }
    virtual bool BLoggedOn() { return logged_on; }
    virtual bool BSecure() { return logged_on && secure_asked; }
#ifdef _WIN32
    virtual uint64_t *GetSteamID(uint64_t *id) {
        *id = 90000000000000001ull;
        return id;
    }
#else
    virtual uint64_t GetSteamID() { return 90000000000000001ull; }
#endif
    virtual bool WasRestartRequested() { return false; }
    virtual void SetMaxPlayerCount(int n) { note("maxplayers " + num(n)); }
    virtual void SetBotPlayerCount(int n) { note("bots " + num(n)); }
    virtual void SetServerName(const char *s) { note(std::string("name ") + s); }
    virtual void SetMapName(const char *s) { note(std::string("map ") + s); }
    virtual void SetPasswordProtected(bool on) { note("password " + num(on)); }
    STUB(SetSpectatorPort)
    STUB(SetSpectatorServerName)
    virtual void ClearAllKeyValues() { note("clearkeys"); }
    virtual void SetKeyValue(const char *k, const char *v) {
        note(std::string("key ") + k + " " + v);
    }
    virtual void SetGameTags(const char *s) { note(std::string("tags ") + s); }
    STUB(SetGameData)
    STUB(SetRegion)
    virtual bool SendUserConnectAndAuthenticate(uint32_t ip, const void *ticket, uint32_t len,
                                                uint64_t *out) {
        std::string t(static_cast<const char *>(ticket), len);
        note("auth " + num(ip) + " " + num(len));
        unsigned long long id = 0;
        int reason = 0;
        if (sscanf(t.c_str(), "deny:%llu:%d", &id, &reason) == 2) {
            *out = id;
            deny(id, reason, "");
            return true;
        }
        if (sscanf(t.c_str(), "id:%llu", &id) == 1) {
            *out = id;
            if (t.find(" wait") == std::string::npos) approve(id);
            return true;
        }
        return false;
    }
    STUB(CreateUnauthenticatedUserConnection)
    virtual void SendUserDisconnect(uint64_t id) { note("disconnect " + num(id)); }
    virtual bool BUpdateUserData(uint64_t id, const char *name, uint32_t score) {
        note("user " + num(id) + " " + name + " " + num(score));
        return true;
    }
    STUB(GetAuthSessionTicket)
    STUB(BeginAuthSession)
    STUB(EndAuthSession)
    STUB(CancelAuthTicket)
    STUB(UserHasLicenseForApp)
    STUB(RequestUserGroupStatus)
    STUB(GetGameplayStats)
    STUB(GetServerReputation)
    STUB(GetPublicIP)
    virtual bool HandleIncomingPacket(const void *data, int len, uint32_t ip, uint16_t port) {
        note("packet " + num(ip) + " " + num(port) + " " + num(len));
        std::string reply("\xff\xff\xff\xffsteam:", 10);
        reply.append(static_cast<const char *>(data), len);
        outgoing.push_back(reply);
        return true;
    }
    virtual int GetNextOutgoingPacket(void *out, int room, uint32_t *ip, uint16_t *port) {
        if (outgoing.empty()) return 0;
        std::string p = outgoing.front();
        outgoing.erase(outgoing.begin());
        if (static_cast<int>(p.size()) > room) return 0;
        memcpy(out, p.data(), p.size());
        *ip = 0x7f000001;
        *port = 27011;
        return p.size();
    }
    virtual void EnableHeartbeats(bool on) { note("heartbeats " + num(on)); }
    virtual void SetHeartbeatInterval(int n) { note("interval " + num(n)); }
};

GameServer server;

class Client {
public:
    STUB(CreateSteamPipe)
    virtual bool BReleaseSteamPipe(int) {
        note("release pipe");
        return true;
    }
    STUB(ConnectToGlobalUser)
    virtual int CreateLocalUser(int *pipe, int type) {
        note("user type " + num(type));
        *pipe = 1;
        return 1;
    }
    virtual void ReleaseUser(int, int) { note("release user"); }
    STUB(GetISteamUser)
    virtual void *GetISteamGameServer(int, int, const char *version) {
        return strcmp(version, "SteamGameServer011") ? nullptr : &server;
    }
    virtual void SetLocalIPBinding(uint32_t ip, uint16_t port) {
        note("bind " + num(ip) + " " + num(port));
    }
    STUB(GetISteamFriends)
    STUB(GetISteamUtils)
    STUB(GetISteamMatchmaking)
    STUB(GetISteamMatchmakingServers)
    STUB(GetISteamGenericInterface)
    STUB(GetISteamUserStats)
    STUB(GetISteamGameServerStats)
    STUB(GetISteamApps)
    STUB(GetISteamNetworking)
    STUB(GetISteamRemoteStorage)
    STUB(GetISteamScreenshots)
    STUB(RunFrame)
    STUB(GetIPCCallCount)
    STUB(SetWarningMessageHook)
    virtual bool BShutdownIfAllPipesClosed() {
        note("shutdown");
        return true;
    }
};

Client client;

}  // namespace

EXPORT void *CreateInterface(const char *name, int *) {
    return strcmp(name, "SteamClient012") ? nullptr : &client;
}

EXPORT bool Steam_BGetCallback(int, Message *out) {
    commands();
    if (queue.empty()) return false;
    current = queue.front().second;
    out->user = 1;
    out->callback = queue.front().first;
    out->param = reinterpret_cast<const uint8_t *>(current.data());
    out->len = current.size();
    queue.erase(queue.begin());
    return true;
}

EXPORT bool Steam_FreeLastCallback(int) { return true; }
