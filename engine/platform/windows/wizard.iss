const
  PageWidth = 760;
  PageHeight = 475;
  Margin = 56;
  White = $FFFFFF;
  Ink = $2A1215;
  Soft = $E8D2D6;
  FR_PRIVATE = $10;
  BM_CLICK = $F5;
  DWMWA_CAPTION_COLOR = 35;

type
  TButtonLook = record
    Button: TBitmapButton;
    Look: String;
    Hot: Boolean;
  end;
  TCursorPoint = record
    X, Y: Longint;
  end;

var
  Buttons: array of TButtonLook;
  Heading, Detail, Folder: TLabel;
  Logo, Track, Fill: TBitmapImage;
  InstallButton, FolderButton, OpenButton, CloseButton: TBitmapButton;
  Shortcut: TNewCheckBox;
  TimerId: LongWord;

function AddFontResource(Name: String; Flags: LongWord; Reserved: LongWord): Integer;
  external 'AddFontResourceExW@gdi32.dll stdcall';
function RemoveFontResource(Name: String; Flags: LongWord; Reserved: LongWord): Boolean;
  external 'RemoveFontResourceExW@gdi32.dll stdcall';
function SetTimer(Window, Id, Every, Callback: LongWord): LongWord;
  external 'SetTimer@user32.dll stdcall';
function KillTimer(Window, Id: LongWord): Boolean;
  external 'KillTimer@user32.dll stdcall';
function GetCursorPos(var Point: TCursorPoint): Boolean;
  external 'GetCursorPos@user32.dll stdcall';
function GetWindowRect(Window: HWND; var Bounds: TRect): Boolean;
  external 'GetWindowRect@user32.dll stdcall';
function DwmSetWindowAttribute(Window: HWND; Attribute: LongWord; var Value: LongWord; Size: LongWord): Integer;
  external 'DwmSetWindowAttribute@dwmapi.dll stdcall delayload';

function WantsShortcut: Boolean;
begin
  Result := Shortcut.Checked;
end;

procedure LoadFont(Name: String);
begin
  ExtractTemporaryFile(Name);
  AddFontResource(ExpandConstant('{tmp}\') + Name, FR_PRIVATE, 0);
end;

procedure UnloadFont(Name: String);
begin
  RemoveFontResource(ExpandConstant('{tmp}\') + Name, FR_PRIVATE, 0);
end;

function Words(Left, Top, Size: Integer; FontName: String; Color: TColor): TLabel;
begin
  Result := TLabel.Create(WizardForm);
  Result.Parent := WizardForm;
  Result.Transparent := True;
  Result.StyleElements := [];
  Result.Font.Name := FontName;
  Result.Font.Height := -ScaleY(Size);
  Result.Font.Color := Color;
  Result.SetBounds(ScaleX(Left), ScaleY(Top), ScaleX(PageWidth - Left - Margin), ScaleY(Size * 3 div 2));
end;

function Picture(Name: String; Left, Top, Width, Height: Integer): TBitmapImage;
begin
  ExtractTemporaryFile(Name);
  Result := TBitmapImage.Create(WizardForm);
  Result.Parent := WizardForm;
  Result.Stretch := True;
  Result.BackColor := clNone;
  Result.PngImage.LoadFromFile(ExpandConstant('{tmp}\') + Name);
  Result.SetBounds(ScaleX(Left), ScaleY(Top), ScaleX(Width), ScaleY(Height));
end;

procedure DrawButton(Index: Integer);
var
  Name: String;
begin
  Name := 'button-' + Buttons[Index].Look;
  if Buttons[Index].Hot then
    Name := Name + '-hover';
  Buttons[Index].Button.PngImage.LoadFromFile(ExpandConstant('{tmp}\') + Name + '.png');
end;

function PushButton(Caption, Look: String; Left, Top: Integer; Click: TNotifyEvent): TBitmapButton;
var
  Index: Integer;
  Face: TLabel;
begin
  Result := TBitmapButton.Create(WizardForm);
  Result.Parent := WizardForm;
  Result.Caption := Caption;
  Result.Stretch := True;
  Result.BackColor := clNone;
  Result.Cursor := crHand;
  Result.OnClick := Click;
  Result.SetBounds(ScaleX(Left), ScaleY(Top), ScaleX(176), ScaleY(46));

  Face := Words(0, 0, 16, 'IBM Plex Sans SmBld', White);
  Face.Parent := Result;
  Face.AutoSize := False;
  Face.Alignment := taCenter;
  Face.Caption := Caption;
  Face.OnClick := Click;
  if Look = 'white' then
    Face.Font.Color := Ink;
  Face.SetBounds(0, (Result.Height - ScaleY(22)) div 2, Result.Width, ScaleY(22));

  Index := GetArrayLength(Buttons);
  SetArrayLength(Buttons, Index + 1);
  Buttons[Index].Button := Result;
  Buttons[Index].Look := Look;
  ExtractTemporaryFile('button-' + Look + '.png');
  ExtractTemporaryFile('button-' + Look + '-hover.png');
  DrawButton(Index);
end;

procedure PressNext(Sender: TObject);
begin
  WizardForm.ActiveControl := WizardForm.NextButton;
  WizardForm.NextButton.OnClick(WizardForm.NextButton);
end;

procedure PressOpen(Sender: TObject);
begin
  WizardForm.RunList.Checked[0] := True;
  PressNext(Sender);
end;

procedure PressClose(Sender: TObject);
begin
  WizardForm.RunList.Checked[0] := False;
  PressNext(Sender);
end;

procedure PressFolder(Sender: TObject);
var
  Chosen: String;
begin
  Chosen := ExtractFileDir(WizardForm.DirEdit.Text);
  if BrowseForFolder('Choose where to install {#AppName}', Chosen, True) then
  begin
    if CompareText(ExtractFileName(Chosen), '{#AppName}') <> 0 then
      Chosen := AddBackslash(Chosen) + '{#AppName}';
    WizardForm.DirEdit.Text := Chosen;
    Folder.Caption := MinimizePathName(Chosen, Folder.Font, ScaleX(440));
  end;
end;

{ Enter presses the hidden Next button even when one of our buttons has the focus. }
function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := WizardForm.ActiveControl <> FolderButton;
  if not Result then
    PressFolder(FolderButton)
  else if WizardForm.ActiveControl = CloseButton then
    WizardForm.RunList.Checked[0] := False;
end;

procedure ShowStandardPage(Standard: Boolean);
begin
  if WizardForm.OuterNotebook.Visible = Standard then
    Exit;
  Logo.Visible := not Standard;
  Heading.Visible := not Standard;
  Detail.Visible := not Standard;
  Track.Visible := False;
  Fill.Visible := False;
  WizardForm.Repaint;
  WizardForm.OuterNotebook.Visible := Standard;
  if Standard then
  begin
    WizardForm.NextButton.Left := WizardForm.CancelButton.Left - WizardForm.NextButton.Width - ScaleX(10);
    WizardForm.CancelButton.Top := WizardForm.ClientHeight - ScaleY(44);
  end
  else
  begin
    WizardForm.NextButton.Left := -ScaleX(2000);
    WizardForm.CancelButton.Top := -ScaleY(2000);
  end;
  WizardForm.NextButton.Top := WizardForm.CancelButton.Top;
end;

procedure Tick(Window, Message, Id, Time: LongWord);
var
  Cursor: TCursorPoint;
  Bounds: TRect;
  Index: Integer;
  Hot: Boolean;
begin
  GetCursorPos(Cursor);
  for Index := 0 to GetArrayLength(Buttons) - 1 do
  begin
    GetWindowRect(Buttons[Index].Button.Handle, Bounds);
    Hot := Buttons[Index].Button.Visible and (Cursor.X >= Bounds.Left) and (Cursor.X < Bounds.Right)
      and (Cursor.Y >= Bounds.Top) and (Cursor.Y < Bounds.Bottom);
    if Hot <> Buttons[Index].Hot then
    begin
      Buttons[Index].Hot := Hot;
      DrawButton(Index);
    end;
  end;
  if (WizardForm.CurPageID = wpSelectDir) or ((WizardForm.CurPageID = wpPreparing)
    and (WizardForm.PreparingErrorBitmapImage.Visible or WizardForm.PreparingYesRadio.Visible)) then
    ShowStandardPage(True);
end;

procedure InitializeWizard;
var
  Title: LongWord;
begin
  LoadFont('FunnelDisplay-SemiBold.ttf');
  LoadFont('IBMPlexSans-Regular.ttf');
  LoadFont('IBMPlexSans-SemiBold.ttf');

  WizardForm.ClientWidth := ScaleX(PageWidth);
  WizardForm.ClientHeight := ScaleY(PageHeight);
  WizardForm.BackButton.Left := -ScaleX(2000);
  if not WizardSilent then
  begin
    Title := $4A1A1E;
    try
      DwmSetWindowAttribute(WizardForm.Handle, DWMWA_CAPTION_COLOR, Title, 4);
    except
    end;
  end;

  Logo := Picture('icon.png', Margin, 52, 72, 72);
  Heading := Words(Margin, 148, 44, 'Funnel Display SemiBold', White);
  Detail := Words(Margin, 208, 17, 'IBM Plex Sans', Soft);
  InstallButton := PushButton('Install', 'white', Margin - 2, 264, @PressNext);
  FolderButton := PushButton('Change folder', 'plate', Margin + 188, 264, @PressFolder);
  OpenButton := PushButton('Open Studio', 'white', Margin - 2, 264, @PressOpen);
  CloseButton := PushButton('Close', 'plate', Margin + 188, 264, @PressClose);
  Folder := Words(Margin, 328, 14, 'IBM Plex Sans', Soft);
  Shortcut := TNewCheckBox.Create(WizardForm);
  Shortcut.Parent := WizardForm;
  Shortcut.Caption := 'Add a desktop shortcut';
  Shortcut.Font.Name := 'IBM Plex Sans';
  Shortcut.Font.Height := -ScaleY(14);
  Shortcut.SetBounds(ScaleX(Margin), ScaleY(354), ScaleX(240), ScaleY(22));
  Shortcut.Checked := FileExists(ExpandConstant('{userdesktop}\{#AppName}.lnk'));
  Track := Picture('progress-track.png', Margin, 272, 480, 6);
  Fill := Picture('progress-fill.png', Margin, 272, 480, 6);

  TimerId := SetTimer(0, 0, 33, CreateCallback(@Tick));
end;

procedure DeinitializeSetup;
begin
  if TimerId = 0 then
    Exit;
  KillTimer(0, TimerId);
  UnloadFont('FunnelDisplay-SemiBold.ttf');
  UnloadFont('IBMPlexSans-Regular.ttf');
  UnloadFont('IBMPlexSans-SemiBold.ttf');
end;

procedure CurInstallProgressChanged(CurProgress, MaxProgress: Integer);
var
  Part: Extended;
begin
  if MaxProgress <= 0 then
    Exit;
  Part := CurProgress;
  Part := Part / MaxProgress;
  Fill.Width := Round(Part * Track.Width);
  Detail.Caption := IntToStr(Round(Part * 100)) + '%';
end;

procedure CurPageChanged(CurPageID: Integer);
var
  Welcome, Busy, Done, Update: Boolean;
begin
  Welcome := CurPageID = wpWelcome;
  Busy := (CurPageID = wpSelectDir) or (CurPageID = wpPreparing) or (CurPageID = wpInstalling);
  Done := CurPageID = wpFinished;
  Update := WizardForm.PrevAppDir <> '';

  ShowStandardPage(not (Welcome or Busy or Done));
  InstallButton.Visible := Welcome;
  FolderButton.Visible := Welcome and not Update;
  Folder.Visible := Welcome;
  Shortcut.Visible := Welcome;
  Track.Visible := Busy;
  Fill.Visible := Busy;
  OpenButton.Visible := Done;
  CloseButton.Visible := Done;

  if Welcome then
  begin
    Heading.Caption := '{#AppName}';
    Detail.Caption := 'Version {#AppVersion}';
    Folder.Caption := MinimizePathName(WizardForm.DirEdit.Text, Folder.Font, ScaleX(440));
    WizardForm.ActiveControl := WizardForm.NextButton;
  end
  else if Busy then
  begin
    Heading.Caption := 'Installing';
    if CurPageID <> wpInstalling then
    begin
      Fill.Width := 0;
      Detail.Caption := 'Getting ready';
    end;
  end
  else if Done then
  begin
    Heading.Caption := 'Ready to use';
    Detail.Caption := '{#AppName} is installed.';
    WizardForm.ActiveControl := WizardForm.NextButton;
  end;
  if CurPageID = wpSelectDir then
    PostMessage(WizardForm.NextButton.Handle, BM_CLICK, 0, 0);
end;
