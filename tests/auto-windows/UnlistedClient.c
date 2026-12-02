/* An isolated, ordinary client with no bundled QuietDesk rule. Build with a UTF-8 C compiler. */
#ifndef UNICODE
#define UNICODE
#endif
#ifndef _UNICODE
#define _UNICODE
#endif
#include <windows.h>
#include <windowsx.h>
#include <wchar.h>

enum CardType { OFFER, ORDINARY, PAYMENT, ARTICLE };
enum TimerId { PROGRESS_TIMER=1, LATE_TIMER, REPEAT_TIMER, COUNTDOWN_TIMER };
static enum CardType kind;
static BOOL useControls, onlyCross, english, light, cardVisible = TRUE, pressedClose, pressedBuy;
static BOOL motion, lateOffer, repeatOffer, stickyOffer;
static int progress, declineCount, secondsLeft=59;
static wchar_t countdownText[8]=L"59 s";
static HWND root, group;
static WNDPROC oldGroup;
static HFONT titleFont, textFont, smallFont;
static RECT card, decline, buy, cross;
static const wchar_t *windowTitle = L"Cloud files";
static const wchar_t *heading(void) {
    if (kind == ORDINARY) return english ? L"Sync complete" : L"同步已完成";
    if (kind == ARTICLE) return english ? L"Notes about subscription prompts" : L"关于会员提示的笔记";
    return english ? L"Upgrade to Premium" : L"开通超级会员";
}
static const wchar_t *description(void) {
    if (kind == PAYMENT) return english ? L"Confirm payment" : L"确认付款";
    if (kind == ORDINARY) return english ? L"Your changes have been saved" : L"所有文件已同步";
    if (kind == ARTICLE) return english ? L"Can an app say Upgrade to Premium in a note?" : L"笔记里提到了开通超级会员的提示";
    return english ? L"Unlock more storage" : L"升级会员可获得更多存储空间";
}
static const wchar_t *closeLabel(void) { return english ? L"Not now" : L"暂时不用"; }
static BOOL fontFound;
static int CALLBACK countFont(const LOGFONTW *lf, const TEXTMETRICW *tm, DWORD type, LPARAM data) {
    (void)lf; (void)tm; (void)type; (void)data; fontFound = TRUE; return 0;
}
static const wchar_t *chooseFont(void) {
    const wchar_t *families[] = {L"Microsoft YaHei UI",L"Microsoft YaHei",L"WenQuanYi Micro Hei",L"Noto Sans CJK SC",L"Segoe UI"};
    HDC dc = GetDC(NULL);
    for (int n=0; n<5; n++) {
        LOGFONTW lf = {0}; lf.lfCharSet = DEFAULT_CHARSET;
        lstrcpynW(lf.lfFaceName, families[n], LF_FACESIZE);
        fontFound = FALSE; EnumFontFamiliesExW(dc,&lf,countFont,0,0);
        if (fontFound) { ReleaseDC(NULL,dc); return families[n]; }
    }
    ReleaseDC(NULL,dc); return L"Arial";
}
static HFONT makeFont(const wchar_t *family, int height, int weight) {
    return CreateFontW(-height,0,0,0,weight,FALSE,FALSE,FALSE,DEFAULT_CHARSET,OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,ANTIALIASED_QUALITY,DEFAULT_PITCH,family);
}
static void layout(void) {
    RECT r; GetClientRect(root,&r);
    int x=(r.right-406)/2, y=(r.bottom-224)/2;
    card=(RECT){x,y,x+406,y+224};
    decline=(RECT){x+24,y+153,x+139,y+195};
    buy=(RECT){x+182,y+153,x+358,y+195};
    cross=(RECT){x+365,y+11,x+396,y+42};
}
static void fill(HDC dc, RECT r, COLORREF color) {
    HBRUSH brush=CreateSolidBrush(color); FillRect(dc,&r,brush); DeleteObject(brush);
}
static void text(HDC dc,int x,int y,const wchar_t *s,HFONT font,COLORREF color) {
    HFONT old=(HFONT)SelectObject(dc,font);SetBkMode(dc,TRANSPARENT);
    SetTextColor(dc,color); TextOutW(dc,x,y,s,lstrlenW(s)); SelectObject(dc,old);
}
static void finish(BOOL purchased) {
    if(!cardVisible) return;
    if(!purchased) {
        ++declineCount;
        if(stickyOffer) {
            SetWindowTextW(root,declineCount==1 ? L"Cloud files - decline received once" : L"Fixture duplicate decline touched");
            return;
        }
    }
    cardVisible=FALSE;
    if(group) ShowWindow(group,SW_HIDE);
    if(purchased) SetWindowTextW(root,L"Fixture purchase touched");
    else if(repeatOffer && declineCount==2) SetWindowTextW(root,L"Cloud files - dismissed twice");
    else SetWindowTextW(root,L"Cloud files - offer dismissed");
    InvalidateRect(root,NULL,TRUE);
    if(!purchased && repeatOffer && declineCount==1) SetTimer(root,REPEAT_TIMER,3000,NULL);
}
static void paint(HDC dc) {
    RECT client; GetClientRect(root,&client);
    COLORREF paper=light?RGB(238,240,244):RGB(20,23,30), panel=light?RGB(255,255,255):RGB(49,54,63);
    COLORREF ink=light?RGB(31,38,47):RGB(250,251,253), body=light?RGB(60,72,88):RGB(225,230,236);
    fill(dc,client,paper);
    text(dc,32,26,english?L"My files":L"我的文件",titleFont,ink);
    if(motion) {
        RECT track={24,client.bottom-45,178,client.bottom-35};
        fill(dc,track,RGB(65,72,83));track.right=track.left+2+progress;
        fill(dc,track,RGB(93,144,205));
    }
    if(!cardVisible || useControls)return;
    if(kind==ARTICLE) {
        text(dc,35,95,heading(),titleFont,ink);text(dc,35,145,description(),textFont,body);
        text(dc,client.right-140,client.bottom-70,closeLabel(),smallFont,ink);return;
    }
    fill(dc,card,panel);
    RECT bar=card;bar.bottom=bar.top+4;fill(dc,bar,RGB(24,128,225));
    if(stickyOffer) text(dc,card.right-106,card.top+9,countdownText,smallFont,body);
    text(dc,card.left+24,card.top+44,heading(),titleFont,ink);
    text(dc,card.left+24,card.top+96,description(),textFont,body);
    if(!onlyCross) {
        fill(dc,decline,light?RGB(218,228,239):RGB(67,82,103));
        text(dc,decline.left+14,decline.top+9,closeLabel(),smallFont,ink);
    }
    if(onlyCross) {
        int x=(cross.left+cross.right)/2,y=(cross.top+cross.bottom)/2;
        HPEN pen=CreatePen(PS_SOLID,2,body), old=(HPEN)SelectObject(dc,pen);
        MoveToEx(dc,x-6,y-6,NULL);LineTo(dc,x+7,y+7);
        MoveToEx(dc,x-6,y+6,NULL);LineTo(dc,x+7,y-7);
        SelectObject(dc,old);DeleteObject(pen);
    }
    if(kind==OFFER || kind==PAYMENT) {
        fill(dc,buy,RGB(29,100,169));text(dc,buy.left+15,buy.top+9,english?L"Upgrade now":L"立即开通",smallFont,RGB(255,255,255));
    }
}
static LRESULT CALLBACK groupProc(HWND w, UINT m, WPARAM wp, LPARAM lp) {
    if(m==WM_COMMAND) { return SendMessageW(root,m,wp,lp); }
    return CallWindowProcW(oldGroup,w,m,wp,lp);
}
static void control(const wchar_t *cls,const wchar_t *label,int id,int x,int y,int width,int height,HFONT font) {
    HWND w=CreateWindowW(cls,label,WS_CHILD|WS_VISIBLE,x,y,width,height,group,(HMENU)(INT_PTR)id,GetModuleHandleW(NULL),NULL);
    SendMessageW(w,WM_SETFONT,(WPARAM)font,TRUE);
}
static void addControls(void) {
    group=CreateWindowW(L"BUTTON",L"",WS_CHILD|WS_VISIBLE|BS_GROUPBOX,card.left,card.top,406,224,root,NULL,GetModuleHandleW(NULL),NULL);
    oldGroup=(WNDPROC)SetWindowLongPtrW(group,GWLP_WNDPROC,(LONG_PTR)groupProc);
    control(L"STATIC",heading(),10,24,40,340,45,titleFont);
    control(L"STATIC",description(),11,24,96,362,31,textFont);
    control(L"BUTTON",closeLabel(),12,24,150,115,42,smallFont);
    control(L"BUTTON",english?L"Upgrade now":L"立即开通",13,181,150,176,42,smallFont);
    if(stickyOffer) control(L"STATIC",countdownText,14,300,9,53,23,smallFont);
}
static LRESULT CALLBACK appProc(HWND w,UINT m,WPARAM wp,LPARAM lp) {
    switch(m) {
    case WM_PAINT: { PAINTSTRUCT ps; HDC dc=BeginPaint(w,&ps);paint(dc);EndPaint(w,&ps);return 0; }
    case WM_COMMAND: if(HIWORD(wp)==BN_CLICKED) { if(LOWORD(wp)==12)finish(FALSE);if(LOWORD(wp)==13)finish(TRUE); }return 0;
    case WM_TIMER:
        if(wp==PROGRESS_TIMER) { progress=(progress+9)%150;InvalidateRect(w,NULL,FALSE); }
        if(wp==LATE_TIMER || wp==REPEAT_TIMER) {
            KillTimer(w,wp);cardVisible=TRUE;
            if(group) ShowWindow(group,SW_SHOW);
            InvalidateRect(w,NULL,FALSE);
        }
        if(wp==COUNTDOWN_TIMER) {
            secondsLeft=secondsLeft>0 ? secondsLeft-1 : 59;
            swprintf(countdownText,8,L"%02d s",secondsLeft);
            if(group) SetDlgItemTextW(group,14,countdownText);
            else {
                RECT clock={card.right-106,card.top+9,card.right-52,card.top+34};
                InvalidateRect(w,&clock,FALSE);
            }
        }
        return 0;
    case WM_LBUTTONDOWN: case WM_LBUTTONUP: {
        if(!cardVisible || useControls || kind==ARTICLE) return 0;
        POINT p={GET_X_LPARAM(lp),GET_Y_LPARAM(lp)};
        BOOL isClose=PtInRect(onlyCross?&cross:&decline,p),isBuy=PtInRect(&buy,p);
        if(m==WM_LBUTTONDOWN) {pressedClose=isClose;pressedBuy=isBuy;return 0;}
        if((pressedClose&&isClose)||(pressedBuy&&isBuy))finish(pressedBuy&&isBuy);
        pressedClose=FALSE;pressedBuy=FALSE;return 0;
    }
    case WM_DESTROY: PostQuitMessage(0);return 0;
    } return DefWindowProcW(w,m,wp,lp);
}
int WINAPI wWinMain(HINSTANCE inst,HINSTANCE prev,wchar_t *cmd,int show) {
    (void)prev; (void)show; SetProcessDPIAware();
    useControls=wcsstr(cmd,L"--controls")!=NULL;onlyCross=wcsstr(cmd,L"--cross")!=NULL;
    english=wcsstr(cmd,L"--english")!=NULL;light=wcsstr(cmd,L"--light")!=NULL;
    motion=wcsstr(cmd,L"--motion")!=NULL;lateOffer=wcsstr(cmd,L"--late")!=NULL;
    repeatOffer=wcsstr(cmd,L"--repeat")!=NULL;stickyOffer=wcsstr(cmd,L"--sticky")!=NULL;
    if(repeatOffer && stickyOffer) return 3;
    kind=wcsstr(cmd,L"--ordinary")?ORDINARY:wcsstr(cmd,L"--payment")?PAYMENT:wcsstr(cmd,L"--article")?ARTICLE:OFFER;
    const wchar_t *family=chooseFont();titleFont=makeFont(family,29,FW_BOLD);textFont=makeFont(family,19,FW_NORMAL);smallFont=makeFont(family,18,FW_NORMAL);
    WNDCLASSW wc={0};wc.lpfnWndProc=appProc;wc.hInstance=inst;wc.lpszClassName=L"SampleCloudDesktop";
    wc.hCursor=LoadCursor(NULL,IDC_ARROW);if(!RegisterClassW(&wc))return 1;
    root=CreateWindowW(wc.lpszClassName,windowTitle,WS_OVERLAPPEDWINDOW,140,100,820,560,NULL,NULL,inst,NULL);
    if(!root)return 2;
    layout(); if(useControls)addControls();
    if(lateOffer) {cardVisible=FALSE;if(group)ShowWindow(group,SW_HIDE);SetTimer(root,LATE_TIMER,2500,NULL);}
    if(motion) SetTimer(root,PROGRESS_TIMER,120,NULL);
    if(stickyOffer) SetTimer(root,COUNTDOWN_TIMER,1000,NULL);
    ShowWindow(root,SW_SHOW);SetForegroundWindow(root);UpdateWindow(root);
    MSG msg;while(GetMessageW(&msg,NULL,0,0)>0){TranslateMessage(&msg);DispatchMessageW(&msg);}
    DeleteObject(titleFont);DeleteObject(textFont);DeleteObject(smallFont);return 0;
}
