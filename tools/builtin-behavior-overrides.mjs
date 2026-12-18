const metadataOverrides = {
  GROTATE: { capability: "graphics", suspension: "host" },
  GETCHARA: { capability: "vm", suspension: "never" },
  GETSPCHARA: { capability: "vm", suspension: "never" },
  DT_ROW_ADD: { capability: "time", suspension: "host" },
  GETLINESTR: { capability: "console", suspension: "host" },
  GETMEMORYUSAGE: { capability: "vm", suspension: "host" },
  CHKCHARADATA: { capability: "filesystem", suspension: "host" },
  CHKGLOBALDATA: { capability: "filesystem", suspension: "host" },
  CHKVARDATA: { capability: "filesystem", suspension: "host" },
  EXISTSOUND: { capability: "audio", suspension: "host" },
  HTML_ESCAPE: { capability: "vm", suspension: "never" },
  HTML_TOPLAINTEXT: { capability: "vm", suspension: "never" },
  PRINTCLENGTH: { capability: "vm", suspension: "never" },
  PRINTCPERLINE: { capability: "vm", suspension: "never" },
  SAVENOS: { capability: "vm", suspension: "never" },
  CHKFONT: { capability: "console", suspension: "host" },
  CLIENTHEIGHT: { capability: "console", suspension: "host" },
  CLIENTWIDTH: { capability: "console", suspension: "host" },
  ISACTIVE: { capability: "console", suspension: "host" },
  HTML_PRINT_ISLAND: { capability: "console", suspension: "never" },
  HTML_PRINT_ISLAND_CLEAR: { capability: "console", suspension: "never" },
  HTML_STRINGLEN: { capability: "console", suspension: "host" },
  HTML_STRINGLINES: { capability: "console", suspension: "host" },
  HTML_SUBSTRING: { capability: "console", suspension: "host" },
  OUTPUTLOG: { capability: "filesystem", suspension: "host" },
  LOADVAR: { termination: "fault" },
  SAVEVAR: { termination: "fault" },
  SETBGIMAGE: { capability: "graphics", suspension: "host" },
  REMOVEBGIMAGE: { capability: "graphics", suspension: "host" },
  CLEARBGIMAGE: { capability: "graphics", suspension: "host" },
  UPDATECHECK: { capability: "network", suspension: "host" },
  THROW: { termination: "fault" },
};
const constantArgumentBuiltins = new Set([
  "ABS",
  "CBRT",
  "CHARATU",
  "COLOR_FROMNAME",
  "COLOR_FROMRGB",
  "CONVERT",
  "ENCODETOUNI",
  "ESCAPE",
  "EXPONENT",
  "GETBIT",
  "INRANGE",
  "ISNUMERIC",
  "LIMIT",
  "LOG",
  "LOG10",
  "MAX",
  "MIN",
  "POWER",
  "REPLACE",
  "SIGN",
  "SQRT",
  "STRCOUNT",
  "STRLENSU",
  "TOFULL",
  "TOHALF",
  "TOINT",
  "TOLOWER",
  "TOSTR",
  "TOUPPER",
  "UNICODE",
  "UNICODEBYTE",
]);
const constantEvaluationOverrides = {
  ...Object.fromEntries([...constantArgumentBuiltins].map((name) => [name, "arguments"])),
  GETDEFBGCOLOR: "context",
  GETDEFCOLOR: "context",
  GETFOCUSCOLOR: "context",
  STRLENS: "context",
  STRLENSU: "context",
  TR_NAME: "context",
  VARSIZE: "context",
};

const capabilityRules = [
  [(name) => name === "PUTFORM", "vm"],
  [(name) => /^(?:CLEARTEXTBOX|GETTEXTBOX|MOVETEXTBOX|RESUMETEXTBOX|SETTEXTBOX)$/.test(name), "input"],
  [(name) => /^(?:GETTIME|GETTIMES|GETSECOND|GETMILLISECOND)$/.test(name), "time"],
  [(name) => /^(?:INPUT|TINPUT|ONEB?INPUT|BINPUT|BREAKBUTTON|WAIT|MOUSE|GETKEY|GETMOUSE|SETTEXTBOX|GETTEXTBOX)/.test(name), "input"],
  [(name) => /^(?:SAVE|LOAD|CHKDATA|DELDATA|ENUMFILES|EXISTFILE|FIND_|GETFILE|PUTFORM)/.test(name), "filesystem"],
  [(name) => isGraphicsName(name) || /^(?:CBG|SPRITE|HTML_|PRINT_IMG|SETBGIMAGE|CLEARBGIMAGE|BITMAP_)/.test(name), "graphics"],
  [(name) => /^(?:PLAY|STOP|SETBGM|SETSOUND|EXISTSOUND)/.test(name), "audio"],
  [(name) => name.startsWith("ASYNC"), "async"],
];

const specialCapabilityRules = [
  [(name) => /^(?:HTML_PRINT|HTML_PRINT_ISLAND|HTML_PRINT_ISLAND_CLEAR|HTML_STRINGLEN|HTML_STRINGLINES|HTML_SUBSTRING)$/.test(name), "html"],
  [(name) => /^(?:CHKFONT|FONT|GETFONT|SETFONT|G(?:GET|SET)FONT)/.test(name), "font"],
  [(name) => /^(?:SPRITE|CBG.*SPRITE|GDRAWSPRITE)/.test(name), "sprite"],
  [(name) => /^(?:PLAYBGM|PLAYSOUND|STOPBGM|STOPSOUND|SETBGM|SETSOUND|EXISTSOUND)/.test(name), "audio"],
  [(name) => /^(?:G(?:CLEAR|CREATE|DASHSTYLE|DISPOSE|DRAW|FILL|GET|HEIGHT|LOAD|ROTATE|SAVE|SET|WIDTH)|CBG|PRINT_IMG|(?:SET|CLEAR|REMOVE)BGIMAGE|BITMAP_)/.test(name), "gfx"],
];

const suspensionRules = [
  [(name) => name === "PUTFORM", "never"],
  [(name) => /^(?:CLEARTEXTBOX|GETTEXTBOX|MOVETEXTBOX|RESUMETEXTBOX|SETTEXTBOX)$/.test(name), "host"],
  [(name) => /^(?:GETTIME|GETTIMES|GETSECOND|GETMILLISECOND)$/.test(name), "host"],
  [(name) => /^(?:INPUT|TINPUT|ONEB?INPUT|BINPUT|WAIT|TWAIT)/.test(name), "input"],
  [(name) => /^(?:SAVE|LOAD|CHKDATA|DELDATA|ENUMFILES|EXISTFILE|FIND_|GETFILE|PUTFORM)/.test(name), "host"],
  [(name) => /^(?:AWAIT|PLAY|STOP|SETBGM|SETSOUND|CBG|SPRITE|HTML_)/.test(name) || isGraphicsName(name), "host"],
  [(name) => /^(?:ASYNC)/.test(name), "yield"],
];

function classify(rules, name, fallback) {
  return rules.find(([matches]) => matches(name))?.[1] ?? fallback;
}

function isGraphicsName(name) {
  return /^G(?:CLEAR|CREATE|DASHSTYLE|DISPOSE|DRAW|FILL|GET|HEIGHT|LOAD|ROTATE|SAVE|SET|WIDTH)/.test(name);
}

export function classifyBuiltin(name) {
  return {
    capability: classify(capabilityRules, name, "vm"),
    specialCapability: classify(specialCapabilityRules, name, null),
    suspension: classify(suspensionRules, name, "never"),
  };
}

export { isGraphicsName, metadataOverrides, constantEvaluationOverrides };

