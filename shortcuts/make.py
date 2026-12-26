"""Writes the Shortcut "Phone Drop" as an unsigned file in shortcuts/unsigned.

A phone only adds a Shortcut that Apple has signed. Signing needs a Mac (`shortcuts sign --mode anyone`)
or a signing service; this one was signed by sign.shortcuty.app. The result goes in this folder, and from
there into the program. signed-from.txt has the SHA-256 of the unsigned file, so the checks notice when
the Shortcut changed and has to be signed again. link.txt is its iCloud link, and link-from.txt the same for that.

There is no address in it. The laptop's page shows a code, and the phone gets the address from that:
either the page behind the code runs the Shortcut with "phonedrop:<address>", or the Shortcut scans the
code itself the first time. It keeps the address, and what it gets, in a folder on the phone itself: the usual
place for Shortcuts is in iCloud Drive, and with that off they stop with "Location Doesn't Exist".
"""
import plistlib
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
FOLDER = "Phone Drop"
FILE = f"{FOLDER}/Laptop address.txt"
# "On My iPhone", the way Shortcuts itself writes it. Without the domain, only the newest iOS finds it.
ON_THE_PHONE = {
    "fileLocation": {"WFFileLocationType": "LocalStorage", "fileProviderDomainID": "com.apple.FileProvider.LocalStorage", "relativeSubpath": ""},
    "filename": "File Provider Storage", "displayName": "On My iPhone",
}
START = "phonedrop:"
# No other conditions: when a phone adds a Shortcut, it can lose the text that an If compares with, and then
# stops there with "Please choose a value for each parameter in this action".
HAS_VALUE, HAS_NONE = 100, 101
SHARE_SHEET = {"Type": "ExtensionInput"}
THINGS = {"Type": "Variable", "VariableName": "Things"}
PICK = {"Type": "Variable", "VariableName": "Pick"}
NOW = {"Type": "CurrentDate"}
REPEAT_ITEM = {"Type": "Variable", "VariableName": "Repeat Item"}
INPUTS = [f"WF{kind}ContentItem" for kind in (
    "App AppStoreApp Article Contact Date EmailAddress Folder GenericFile Image iTunesProduct Location "
    "DCMapsLink AVAsset PDF PhoneNumber RichText SafariWebPage String URL").split()]


class Shortcut:
    def __init__(self):
        self.actions = []

    def add(self, action, output=None, **parameters):
        """Adds an action. Returns a way to use its result further on."""
        number = str(uuid.uuid5(uuid.NAMESPACE_URL, f"phonedrop/{len(self.actions)}/{action}")).upper()
        if output:
            parameters["UUID"] = number
        self.actions.append({"WFWorkflowActionIdentifier": f"is.workflow.actions.{action}", "WFWorkflowActionParameters": parameters})
        return {"Type": "ActionOutput", "OutputName": output, "OutputUUID": number}

    def block(self, action, **parameters):
        """If or Repeat: with shortcut.block(...): adds what is inside."""
        return Block(self, action, parameters)

    def when(self, value, condition):
        return self.block("conditional", WFCondition=condition, WFInput={"Type": "Variable", "Variable": whole(value)})

    def each(self, value):
        return self.block("repeat.each", WFInput=whole(value))

    def stop(self):
        self.add("exit")

    def notify(self, *text):
        self.add("notification", WFNotificationActionBody=words(*text))

    def alert(self, title, *text, cancel=False):
        self.add("alert", WFAlertActionTitle=title, WFAlertActionMessage=words(*text), WFAlertActionCancelButtonShown=cancel)

    def keep(self, name, value):
        self.add("setvariable", WFVariableName=name, WFInput=whole(value))

    def time(self, date):
        return self.add("format.date", "Formatted Date", WFDate=words(date), WFDateFormatStyle="Custom", WFDateFormat="yyyy-MM-dd-HH-mm-ss")

    def get(self, *url):
        return self.add("downloadurl", "Contents of URL", WFURL=words(*url), WFHTTPMethod="GET")

    def match(self, text, pattern):
        return self.add("text.match", "Matches", text=words(text), WFMatchTextPattern=pattern, WFMatchTextCaseSensitive=True)

    def value(self, dictionary, key):
        return self.add("getvalueforkey", "Dictionary Value", WFGetDictionaryValueType="Value", WFInput=whole(dictionary),
                        WFDictionaryKey=words(key) if isinstance(key, dict) else key)

    def save(self, thing, *path, replace):
        self.add("documentpicker.save", "Saved File", WFInput=whole(thing), WFFolder=ON_THE_PHONE, WFAskWhereToSave=False,
                 WFSaveFileOverwrite=replace, WFFileDestinationPath=words(*path))

    def write(self, name, color, glyph):
        shortcut = {
            "WFWorkflowActions": self.actions,
            "WFWorkflowClientVersion": "4711",
            "WFWorkflowHasOutputFallback": False,
            "WFWorkflowHasShortcutInputVariables": True,
            "WFWorkflowIcon": {"WFWorkflowIconStartColor": color, "WFWorkflowIconGlyphNumber": glyph},
            "WFWorkflowImportQuestions": [],
            "WFWorkflowInputContentItemClasses": INPUTS,
            "WFWorkflowMinimumClientVersion": 1113,
            "WFWorkflowMinimumClientVersionString": "1113",
            "WFWorkflowOutputContentItemClasses": [],
            "WFQuickActionSurfaces": [],
            "WFWorkflowTypes": ["ActionExtension", "WFWorkflowTypeShowInSearch"],
        }
        folder = HERE / "unsigned"
        folder.mkdir(exist_ok=True)
        (folder / f"{name}.shortcut").write_bytes(plistlib.dumps(shortcut))
        print(f"{name}: {len(self.actions)} actions")


class Block:
    def __init__(self, shortcut, action, parameters):
        self.shortcut, self.action, self.parameters = shortcut, action, parameters
        self.group = str(uuid.uuid5(uuid.NAMESPACE_URL, f"phonedrop/group/{len(shortcut.actions)}/{action}")).upper()

    def __enter__(self):
        self.shortcut.add(self.action, GroupingIdentifier=self.group, WFControlFlowMode=0, **self.parameters)
        return self

    def otherwise(self):
        self.shortcut.add(self.action, GroupingIdentifier=self.group, WFControlFlowMode=1)

    def __exit__(self, *_):
        self.results = self.shortcut.add(self.action, "Repeat Results", GroupingIdentifier=self.group, WFControlFlowMode=2)


def whole(value):
    """A result as it is: a photo stays a photo."""
    return {"Value": {key: part for key, part in value.items() if part}, "WFSerializationType": "WFTextTokenAttachment"}


def words(*parts):
    """Text with results in it."""
    text, places = "", {}
    for part in parts:
        if isinstance(part, dict):
            places[f"{{{len(text.encode('utf-16-le')) // 2}, 1}}"] = {key: piece for key, piece in part.items() if piece}
            part = "\ufffc"
        text += part
    return {"Value": {"string": text, "attachmentsByRange": places}, "WFSerializationType": "WFTextTokenString"}


def field(name, value, is_file):
    value = {"Value": whole(value), "WFSerializationType": "WFTokenAttachmentParameterState"} if is_file else words(value)
    return {"WFItemType": 5 if is_file else 0, "WFKey": words(name), "WFValue": value}


def link(it, address):
    """Keeps the address this phone gets, if the laptop answers."""
    answer = it.get(address, "waiting")
    laptop = it.value(answer, "laptop")
    with it.when(laptop, HAS_VALUE):
        it.save(it.value(answer, "address"), FILE, replace=True)
        it.notify("Linked to ", laptop, ". Copy something and run Phone Drop to send it.")
        it.stop()
    it.alert("Not linked", "That wasn't the code from Phone Drop on your laptop.")
    it.stop()


def scan(it, *why):
    it.alert("Link your laptop", *why, "Open Phone Drop on your laptop, then scan the code it shows.", cancel=True)
    link(it, it.add("gettext", "Text", WFTextActionText=words(it.add("scanbarcode", "QR/Barcode"))))


def collect(it, address):
    things = it.get(address, "collect")
    text = it.value(things, "text")
    with it.when(text, HAS_VALUE):
        it.add("setclipboard", WFInput=whole(text))
    with it.each(it.value(things, "photos")):
        it.add("savetocameraroll", "Saved Photo Media", WFInput=whole(it.get(REPEAT_ITEM)), WFCameraRollSelectedGroup="Recents")
    with it.each(it.value(things, "files")):
        file = it.get(it.value(REPEAT_ITEM, "address"))
        it.save(file, f"{FOLDER}/", it.value(REPEAT_ITEM, "name"), replace=False)
    it.notify(it.value(things, "message"))
    it.stop()


def phone_drop():
    it = Shortcut()
    it.add("file.createfolder", "Folder", WFFilePath=FOLDER, WFFolder=ON_THE_PHONE)  # nothing happens if it is there
    given = it.add("gettext", "Text", WFTextActionText=words(SHARE_SHEET))
    start = it.match(given, f"^{START}http")
    with it.when(start, HAS_VALUE):  # from the page behind the laptop's code
        address = it.match(given, r"http\S+")
        host = it.add("geturlcomponent", "Component of URL", WFURL=words(address), WFURLComponent="Host")
        # Any web page could ask to run this, so the person decides.
        it.alert("Link this phone?", "What you send will go to ", host, ". Only continue if you just scanned the code on your laptop.", cancel=True)
        link(it, address)

    file = it.add("documentpicker.open", "File", WFFile=ON_THE_PHONE, WFGetFilePath=FILE, WFFileErrorIfNotFound=False)
    with it.when(file, HAS_NONE):
        scan(it)
    address = it.add("gettext", "Text", WFTextActionText=words(file))

    with it.when(SHARE_SHEET, HAS_VALUE) as shared:
        it.keep("Things", SHARE_SHEET)
        shared.otherwise()
        screenshot = it.add("getlastscreenshot", "Latest Screenshots", WFGetLatestPhotoCount=1)
        with it.when(screenshot, HAS_VALUE):
            taken = it.time(it.add("properties.images", "Date Taken", WFInput=whole(screenshot), WFContentItemPropertyName="Date Taken"))
        # The laptop decides what this run is for, so that can change without everyone adding the Shortcut again.
        news = it.get(address, "waiting?now=", it.time(NOW), "&screenshot=", taken)
        unlinked = it.value(news, "unlinked")
        with it.when(unlinked, HAS_VALUE):
            scan(it, unlinked, " ")
        it.keep("Pick", it.value(news, "pick"))
        choices = it.value(news, "choices")
        with it.when(choices, HAS_VALUE):
            it.keep("Pick", it.add("choosefromlist", "Chosen Item", WFInput=whole(choices), WFChooseFromListActionPrompt=words(it.value(news, "question"))))
        with it.when(it.value(it.value(news, "gets"), PICK), HAS_VALUE):
            collect(it, address)
        with it.when(it.value(it.value(news, "shots"), PICK), HAS_VALUE) as picked:
            it.keep("Things", screenshot)
            picked.otherwise()
            it.keep("Things", it.add("getclipboard", "Clipboard"))

    with it.each(THINGS) as sent:
        fields = {"WFDictionaryFieldValueItems": [field("text", REPEAT_ITEM, False), field("file", REPEAT_ITEM, True)]}
        it.add("downloadurl", "Contents of URL", WFURL=words(address, "send"), WFHTTPMethod="POST", WFHTTPBodyType="Form",
               WFFormValues={"Value": fields, "WFSerializationType": "WFDictionaryFieldValue"})
    with it.when(sent.results, HAS_VALUE) as anything:
        it.notify(sent.results)
        anything.otherwise()
        it.notify("Nothing to send. Copy something first.")
    it.write("Phone Drop", 463140863, 59818)


if __name__ == "__main__":
    phone_drop()
