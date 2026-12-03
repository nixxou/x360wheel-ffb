// Essai DirectInput du G920 virtuel, comme un jeu : trouve le volant 046D:C262, puis crée et
// joue des effets (force constante, ressort, sinus). Sert à vérifier toute la chaîne
// jeu → DirectInput → pilote OEM (x360wheel_ffb_oem.dll) → application → volant.
//
//   di_ffb_test.exe          liste les volants, puis joue les effets (le volant bouge)
//   di_ffb_test.exe --list   liste seulement
//
// Compilation : tools\di-ffb-test\build.cmd (Visual Studio, x64).

#define DIRECTINPUT_VERSION 0x0800
#include <windows.h>
#include <dinput.h>
#include <stdio.h>

static IDirectInput8W* g_di = nullptr;
static GUID g_wheel = {};
static bool g_found = false;

static BOOL CALLBACK OnDevice(const DIDEVICEINSTANCEW* d, void*)
{
    const DWORD vidpid = d->guidProduct.Data1;
    wprintf(L"  %-48ls  VID %04X PID %04X\n", d->tszProductName, LOWORD(vidpid), HIWORD(vidpid));
    if (vidpid == MAKELONG(0x046D, 0xC262) && !g_found)
    {
        g_wheel = d->guidInstance;
        g_found = true;
    }
    return DIENUM_CONTINUE;
}

static void Check(const char* what, HRESULT hr)
{
    printf("  %-34s %s (0x%08lX)\n", what, SUCCEEDED(hr) ? "ok" : "ECHEC", (unsigned long)hr);
}

static void Status(IDirectInputEffect* e, const char* label)
{
    DWORD s = 0;
    HRESULT hr = e->GetEffectStatus(&s);
    printf("  etat %-29s %s (0x%08lX)\n", label, (s & DIEGES_PLAYING) ? "en lecture" : "arrete", (unsigned long)hr);
}

int wmain(int argc, wchar_t** argv)
{
    const bool listOnly = argc > 1 && wcscmp(argv[1], L"--list") == 0;
    CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    HRESULT hr = DirectInput8Create(GetModuleHandleW(nullptr), DIRECTINPUT_VERSION, IID_IDirectInput8W, (void**)&g_di, nullptr);
    if (FAILED(hr)) { printf("DirectInput8Create: 0x%08lX\n", (unsigned long)hr); return 1; }

    printf("Volants avec retour de force :\n");
    g_di->EnumDevices(DI8DEVCLASS_GAMECTRL, OnDevice, nullptr, DIEDFL_ATTACHEDONLY | DIEDFL_FORCEFEEDBACK);
    if (!g_found)
    {
        printf("\nG920 (046D:C262) absent de la liste avec retour de force.\nTous les controleurs :\n");
        g_di->EnumDevices(DI8DEVCLASS_GAMECTRL, OnDevice, nullptr, DIEDFL_ATTACHEDONLY);
        return 2;
    }
    printf("G920 trouve.\n");
    if (listOnly) return 0;

    IDirectInputDevice8W* dev = nullptr;
    Check("CreateDevice", hr = g_di->CreateDevice(g_wheel, &dev, nullptr));
    if (FAILED(hr)) return 3;
    Check("SetDataFormat", dev->SetDataFormat(&c_dfDIJoystick2));
    // Le retour de force demande un accès exclusif, lié à une fenêtre de premier niveau du
    // processus : une fenêtre invisible à nous (la console peut appartenir à un autre processus).
    HWND hwnd = CreateWindowExW(0, L"STATIC", L"di_ffb_test", WS_OVERLAPPED, 0, 0, 10, 10, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    Check("SetCooperativeLevel (exclusif)", dev->SetCooperativeLevel(hwnd, DISCL_EXCLUSIVE | DISCL_BACKGROUND));
    Check("Acquire", hr = dev->Acquire());
    if (FAILED(hr)) return 4;
    DIDEVCAPS caps = { sizeof(caps) };
    dev->GetCapabilities(&caps);
    printf("  capacites : flags 0x%08lX (retour de force %s), periode %lu, resolution %lu\n", (unsigned long)caps.dwFlags,
        (caps.dwFlags & DIDC_FORCEFEEDBACK) ? "oui" : "non", (unsigned long)caps.dwFFSamplePeriod, (unsigned long)caps.dwFFMinTimeResolution);
    printf("  pilote OEM charge dans ce processus : %s\n", GetModuleHandleW(L"x360wheel_ffb_oem.dll") ? "oui" : "non");
    DIPROPDWORD ac = {};
    ac.diph.dwSize = sizeof(ac);
    ac.diph.dwHeaderSize = sizeof(DIPROPHEADER);
    ac.diph.dwHow = DIPH_DEVICE;
    ac.dwData = DIPROPAUTOCENTER_OFF;
    Check("Autocentrage coupe", dev->SetProperty(DIPROP_AUTOCENTER, &ac.diph));

    DWORD axes[1] = { DIJOFS_X };
    LONG dir[1] = { 1 };
    DIEFFECT eff = {};
    eff.dwSize = sizeof(DIEFFECT);
    eff.dwFlags = DIEFF_CARTESIAN | DIEFF_OBJECTOFFSETS;
    eff.dwDuration = INFINITE;
    eff.dwGain = DI_FFNOMINALMAX;
    eff.dwTriggerButton = DIEB_NOTRIGGER;
    eff.cAxes = 1;
    eff.rgdwAxes = axes;
    eff.rglDirection = dir;

    // 1. Force constante : 30 % d'un côté, puis de l'autre (mise à jour sans relance).
    printf("\n1. Force constante 30 %%, 2 s d'un cote puis 2 s de l'autre\n");
    DICONSTANTFORCE cf = { 3000 };
    eff.cbTypeSpecificParams = sizeof(cf);
    eff.lpvTypeSpecificParams = &cf;
    IDirectInputEffect* constant = nullptr;
    Check("CreateEffect (constante)", hr = dev->CreateEffect(GUID_ConstantForce, &eff, &constant, nullptr));
    if (SUCCEEDED(hr))
    {
        Check("Start", constant->Start(1, 0));
        Status(constant, "apres Start");
        Sleep(2000);
        cf.lMagnitude = -3000;
        Check("SetParameters (autre cote)", constant->SetParameters(&eff, DIEP_TYPESPECIFICPARAMS));
        Sleep(2000);
        Check("Stop", constant->Stop());
        Status(constant, "apres Stop");
        constant->Release();
    }
    Sleep(500);

    // 2. Ressort centré, 4 s : tourner le volant à la main pour le sentir.
    printf("\n2. Ressort 60 %%, 4 s (tournez le volant a la main)\n");
    DICONDITION cond = {};
    cond.lPositiveCoefficient = 6000;
    cond.lNegativeCoefficient = 6000;
    cond.dwPositiveSaturation = 10000;
    cond.dwNegativeSaturation = 10000;
    eff.cbTypeSpecificParams = sizeof(cond);
    eff.lpvTypeSpecificParams = &cond;
    IDirectInputEffect* spring = nullptr;
    Check("CreateEffect (ressort)", hr = dev->CreateEffect(GUID_Spring, &eff, &spring, nullptr));
    if (SUCCEEDED(hr))
    {
        Check("Start", spring->Start(1, 0));
        Sleep(4000);
        Check("Stop", spring->Stop());
        spring->Release();
    }
    Sleep(500);

    // 3. Sinus 3 Hz, 25 %, 3 s : rendu par la direction (lent).
    printf("\n3. Sinus 3 Hz 25 %%, 3 s\n");
    DIPERIODIC per = {};
    per.dwMagnitude = 2500;
    per.dwPeriod = 333333; // µs
    eff.cbTypeSpecificParams = sizeof(per);
    eff.lpvTypeSpecificParams = &per;
    eff.dwDuration = 3 * DI_SECONDS;
    IDirectInputEffect* sine = nullptr;
    Check("CreateEffect (sinus)", hr = dev->CreateEffect(GUID_Sine, &eff, &sine, nullptr));
    if (SUCCEEDED(hr))
    {
        Check("Start", sine->Start(1, 0));
        Sleep(1000);
        Status(sine, "pendant la lecture");
        Sleep(2500);
        Status(sine, "apres sa duree");
        sine->Release();
    }

    Check("SendForceFeedbackCommand(STOPALL)", dev->SendForceFeedbackCommand(DISFFC_STOPALL));
    dev->Unacquire();
    dev->Release();
    g_di->Release();
    printf("\nfini\n");
    return 0;
}
