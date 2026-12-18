import { arrayAggregateSignature, arrayCountSignature, arrayFindSignature, bitCommandSignature, characterFindSignature, colorCommandSignature, commandAndExpressionSignature, commandExpressionSignature, commandForm, commandSignature, csvStatusSignature, csvStringSignature, dataCellSignature, enumNameSignature, expressionForm, expressionSignature, form, inferredMode, inferredType, inputSignature, namedColorCommandSignature, optionalCommandSignature, parameter, parametersOf, printColumnSignature, stringFindSignature, substringSignature, unknownSignature, valueType, xmlAddSignature, xmlGetSignature, xmlRemoveSignature, xmlReplaceSignature, xmlSetSignature } from './builtin-signature-factories.mjs';

const signatureOverrides = {
  CLEARMEMORY: commandExpressionSignature("CLEARMEMORY"),
  GROTATE: {
    status: "documented",
    forms: [
      {
        name: "GROTATE",
        kind: "expression",
        parameters: [
          parameter("graphicsId", "integer", "value"),
          parameter("angle", "integer", "value"),
          parameter("pivotX", "integer", "value", true),
          parameter("pivotY", "integer", "value", true),
        ],
        returns: "integer",
        arity: { min: 2, max: 4 },
        rawArguments: "graphicsId, angle (, pivotX, pivotY)",
        syntax: ["int GROTATE(graphicsId, angle)", "int GROTATE(graphicsId, angle, pivotX, pivotY)"],
      },
      {
        ...commandForm("GROTATE", [
          parameter("graphicsId", "integer", "value"),
          parameter("angle", "integer", "value"),
          parameter("pivotX", "integer", "value", true),
          parameter("pivotY", "integer", "value", true),
        ]),
        arity: { min: 2, max: 4 },
        rawArguments: "graphicsId, angle (, pivotX, pivotY)",
        syntax: ["GROTATE graphicsId, angle", "GROTATE graphicsId, angle, pivotX, pivotY"],
      },
    ],
  },
  INPUTMOUSEKEY: {
    status: "documented",
    forms: [
      {
        ...commandForm("INPUTMOUSEKEY", [
          parameter("timeLimit", "integer", "value", true),
        ]),
        arity: { min: 0, max: 1 },
        rawArguments: "(timeLimit)",
        syntax: ["INPUTMOUSEKEY (timeLimit)"],
      },
    ],
  },
  TR_NAME: expressionSignature("TR_NAME", "string", [
    parameter("tableOrVar", "any", "value"),
    parameter("keyOrIndex", "any", "value"),
  ]),
  CURRENTREDRAW: expressionSignature("CURRENTREDRAW", "integer"),
  REDRAW: commandSignature("REDRAW", [parameter("mode", "integer", "value")]),
  CLIENTHEIGHT: expressionSignature("CLIENTHEIGHT", "integer"),
  CLIENTWIDTH: expressionSignature("CLIENTWIDTH", "integer"),
  REPLACE: commandAndExpressionSignature("REPLACE", "string", [
    parameter("source", "string", "value"),
    parameter("pattern", "string", "value"),
    parameter("replacement", "any", "value"),
    parameter("mode", "integer", "value", true),
  ]),
  CHKDATA: commandExpressionSignature("CHKDATA", [
    parameter("saveID", "integer", "value"),
  ]),
  CHKGLOBALDATA: expressionSignature("CHKGLOBALDATA", "integer", [
    parameter("dummy", "integer", "value"),
  ]),
  CHKCHARADATA: commandExpressionSignature("CHKCHARADATA", [
    parameter("filename", "string", "value"),
  ]),
  LOADTEXT: commandAndExpressionSignature("LOADTEXT", "string", [
    parameter("source", "any", "value"),
    parameter("forceSaveDirectory", "integer", "value", true),
    parameter("forceUtf8", "integer", "value", true),
  ]),
  GETTEXTBOX: expressionSignature("GETTEXTBOX", "string"),
  MOVETEXTBOX: expressionSignature("MOVETEXTBOX", "integer", [
    parameter("x", "integer", "value"),
    parameter("y", "integer", "value"),
    parameter("width", "integer", "value"),
  ]),
  RESUMETEXTBOX: expressionSignature("RESUMETEXTBOX", "integer"),
  SETTEXTBOX: {
    status: "documented",
    forms: [
      commandForm("SETTEXTBOX", [parameter("text", "string", "value")]),
      expressionForm("SETTEXTBOX", "integer", [parameter("text", "string", "value")]),
    ],
  },
  TOOLTIP_CUSTOM: commandSignature("TOOLTIP_CUSTOM", [
    parameter("enabled", "integer", "value"),
  ]),
  TOOLTIP_FORMAT: commandSignature("TOOLTIP_FORMAT", [
    parameter("formatFlags", "integer", "value"),
  ]),
  TOOLTIP_IMG: commandSignature("TOOLTIP_IMG", [
    parameter("enabled", "integer", "value"),
  ]),
  TOOLTIP_SETCOLOR: commandSignature("TOOLTIP_SETCOLOR", [
    parameter("foreground", "integer", "value"),
    parameter("background", "integer", "value"),
  ]),
  TOOLTIP_SETDELAY: commandSignature("TOOLTIP_SETDELAY", [
    parameter("milliseconds", "integer", "value"),
  ]),
  TOOLTIP_SETDURATION: commandSignature("TOOLTIP_SETDURATION", [
    parameter("milliseconds", "integer", "value"),
  ]),
  TOOLTIP_SETFONT: commandSignature("TOOLTIP_SETFONT", [
    parameter("fontName", "string", "value"),
  ]),
  TOOLTIP_SETFONTSIZE: commandSignature("TOOLTIP_SETFONTSIZE", [
    parameter("fontSize", "integer", "value"),
  ]),
  FLOWINPUT: expressionSignature("FLOWINPUT", "integer", [
    parameter("defaultValue", "integer", "value"),
    parameter("enabled", "integer", "value", true),
    parameter("allowSkip", "integer", "value", true),
    parameter("forceSkip", "integer", "value", true),
  ]),
  FLOWINPUTS: expressionSignature("FLOWINPUTS", "integer", [
    parameter("stringMode", "integer", "value"),
    parameter("defaultValue", "string", "value", true),
  ]),
  HOTKEY_STATE: expressionSignature("HOTKEY_STATE", "integer", [
    parameter("index", "integer", "value"),
    parameter("value", "integer", "value"),
  ]),
  HOTKEY_STATE_INIT: expressionSignature("HOTKEY_STATE_INIT", "integer", [
    parameter("size", "integer", "value"),
  ]),
  DEBUGCLEAR: commandSignature("DEBUGCLEAR"),
  DEBUGPRINT: commandSignature("DEBUGPRINT", [
    parameter("text", "string", "value", true),
  ]),
  DEBUGPRINTL: commandSignature("DEBUGPRINTL", [
    parameter("text", "string", "value", true),
  ]),
  DEBUGPRINTFORM: commandSignature("DEBUGPRINTFORM", [
    parameter("form", "string", "value", true),
  ]),
  DEBUGPRINTFORML: commandSignature("DEBUGPRINTFORML", [
    parameter("form", "string", "value", true),
  ]),
  SETBGIMAGE: {
    status: "documented",
    forms: [
      {
        name: "SETBGIMAGE",
        kind: "command",
        parameters: [
          parameter("resourceName", "string", "value"),
          parameter("depthForm", "string", "value", true),
          parameter("opacityForm", "string", "value", true),
        ],
        returns: "none",
        arity: { min: 1, max: 3 },
        rawArguments: "resourceName (, depthForm, opacityForm)",
        syntax: ["SETBGIMAGE resourceName (, depthForm, opacityForm)"],
      },
    ],
  },
  REMOVEBGIMAGE: commandSignature("REMOVEBGIMAGE", [
    parameter("resourceName", "string", "value"),
  ]),
  CLEARBGIMAGE: commandSignature("CLEARBGIMAGE"),
  HTML_GETPRINTEDSTR: {
    status: "documented",
    forms: [
      expressionForm("HTML_GETPRINTEDSTR", "string", []),
      expressionForm("HTML_GETPRINTEDSTR", "string", [
        parameter("lineNo", "integer", "value"),
      ]),
    ],
  },
  HTML_POPPRINTINGSTR: expressionSignature("HTML_POPPRINTINGSTR", "string"),
  HTML_STRINGLEN: {
    status: "documented",
    forms: [
      expressionForm("HTML_STRINGLEN", "integer", [
        parameter("html", "string", "value"),
        parameter("returnPixels", "integer", "value", true),
      ]),
    ],
  },
  HTML_STRINGLINES: expressionSignature("HTML_STRINGLINES", "integer", [
    parameter("html", "string", "value"),
    parameter("width", "integer", "value"),
  ]),
  HTML_SUBSTRING: expressionSignature("HTML_SUBSTRING", "string", [
    parameter("html", "string", "value"),
    parameter("width", "integer", "value"),
  ]),
  MESSKIP: expressionSignature("MESSKIP", "integer"),
  SPRITECREATE: {
    status: "documented",
    forms: [
      expressionForm("SPRITECREATE", "integer", [
        parameter("spriteName", "string", "value"),
        parameter("graphicsId", "integer", "value"),
      ]),
      expressionForm("SPRITECREATE", "integer", [
        parameter("spriteName", "string", "value"),
        parameter("graphicsId", "integer", "value"),
        parameter("x", "integer", "value"),
        parameter("y", "integer", "value"),
        parameter("width", "integer", "value"),
        parameter("height", "integer", "value"),
      ]),
    ],
  },
  CBGCLEAR: commandExpressionSignature("CBGCLEAR"),
  CBGCLEARBUTTON: commandExpressionSignature("CBGCLEARBUTTON"),
  CBGREMOVEBMAP: commandExpressionSignature("CBGREMOVEBMAP"),
  CBGREMOVERANGE: commandExpressionSignature("CBGREMOVERANGE", [
    parameter("zMin", "integer", "value"),
    parameter("zMax", "integer", "value"),
  ]),
  CBGSETBMAPG: commandExpressionSignature("CBGSETBMAPG", [
    parameter("graphicsId", "integer", "value"),
  ]),
  CBGSETBUTTONSPRITE: {
    status: "documented",
    forms: [
      commandForm("CBGSETBUTTONSPRITE", [
        parameter("button", "integer", "value"),
        parameter("normalSprite", "string", "value"),
        parameter("selectedSprite", "string", "value"),
        parameter("x", "integer", "value"),
        parameter("y", "integer", "value"),
        parameter("zDepth", "integer", "value"),
        parameter("tooltip", "string", "value", true),
      ]),
      expressionForm("CBGSETBUTTONSPRITE", "integer", [
        parameter("button", "integer", "value"),
        parameter("normalSprite", "string", "value"),
        parameter("selectedSprite", "string", "value"),
        parameter("x", "integer", "value"),
        parameter("y", "integer", "value"),
        parameter("zDepth", "integer", "value"),
        parameter("tooltip", "string", "value", true),
      ]),
    ],
  },
  CBGSETG: commandExpressionSignature("CBGSETG", [
    parameter("graphicsId", "integer", "value"),
    parameter("x", "integer", "value"),
    parameter("y", "integer", "value"),
    parameter("zDepth", "integer", "value"),
  ]),
  CBGSETSPRITE: commandExpressionSignature("CBGSETSPRITE", [
    parameter("spriteName", "string", "value"),
    parameter("x", "integer", "value"),
    parameter("y", "integer", "value"),
    parameter("zDepth", "integer", "value"),
  ]),
  GDRAWG: {
    status: "documented",
    forms: [
      expressionForm("GDRAWG", "integer", [
        parameter("destinationId", "integer", "value"),
        parameter("sourceId", "integer", "value"),
        parameter("destinationX", "integer", "value"),
        parameter("destinationY", "integer", "value"),
        parameter("destinationWidth", "integer", "value"),
        parameter("destinationHeight", "integer", "value"),
        parameter("sourceX", "integer", "value"),
        parameter("sourceY", "integer", "value"),
        parameter("sourceWidth", "integer", "value"),
        parameter("sourceHeight", "integer", "value"),
      ]),
      expressionForm("GDRAWG", "integer", [
        parameter("destinationId", "integer", "value"),
        parameter("sourceId", "integer", "value"),
        parameter("destinationX", "integer", "value"),
        parameter("destinationY", "integer", "value"),
        parameter("destinationWidth", "integer", "value"),
        parameter("destinationHeight", "integer", "value"),
        parameter("sourceX", "integer", "value"),
        parameter("sourceY", "integer", "value"),
        parameter("sourceWidth", "integer", "value"),
        parameter("sourceHeight", "integer", "value"),
        parameter("colorMatrix", "variable", "reference"),
      ]),
    ],
  },
  GDRAWGWITHROTATE: {
    status: "documented",
    forms: [
      commandForm("GDRAWGWITHROTATE", [
        parameter("destinationId", "integer", "value"),
        parameter("sourceId", "integer", "value"),
        parameter("angle", "integer", "value"),
      ]),
      commandForm("GDRAWGWITHROTATE", [
        parameter("destinationId", "integer", "value"),
        parameter("sourceId", "integer", "value"),
        parameter("angle", "integer", "value"),
        parameter("pivotX", "integer", "value"),
        parameter("pivotY", "integer", "value"),
      ]),
      expressionForm("GDRAWGWITHROTATE", "integer", [
        parameter("destinationId", "integer", "value"),
        parameter("sourceId", "integer", "value"),
        parameter("angle", "integer", "value"),
      ]),
      expressionForm("GDRAWGWITHROTATE", "integer", [
        parameter("destinationId", "integer", "value"),
        parameter("sourceId", "integer", "value"),
        parameter("angle", "integer", "value"),
        parameter("pivotX", "integer", "value"),
        parameter("pivotY", "integer", "value"),
      ]),
    ],
  },
  GDRAWSPRITE: {
    status: "documented",
    forms: [
      expressionForm("GDRAWSPRITE", "integer", [
        parameter("graphicsId", "integer", "value"),
        parameter("spriteName", "string", "value"),
      ]),
      expressionForm("GDRAWSPRITE", "integer", [
        parameter("graphicsId", "integer", "value"),
        parameter("spriteName", "string", "value"),
        parameter("destinationX", "integer", "value"),
        parameter("destinationY", "integer", "value"),
      ]),
      expressionForm("GDRAWSPRITE", "integer", [
        parameter("graphicsId", "integer", "value"),
        parameter("spriteName", "string", "value"),
        parameter("destinationX", "integer", "value"),
        parameter("destinationY", "integer", "value"),
        parameter("destinationWidth", "integer", "value"),
        parameter("destinationHeight", "integer", "value"),
      ]),
      expressionForm("GDRAWSPRITE", "integer", [
        parameter("graphicsId", "integer", "value"),
        parameter("spriteName", "string", "value"),
        parameter("destinationX", "integer", "value"),
        parameter("destinationY", "integer", "value"),
        parameter("destinationWidth", "integer", "value"),
        parameter("destinationHeight", "integer", "value"),
        parameter("colorMatrix", "variable", "reference"),
      ]),
    ],
  },
  GCREATEFROMFILE: {
    status: "documented",
    forms: [
      {
        ...expressionForm("GCREATEFROMFILE", "integer", [
          parameter("graphicsId", "integer", "value"),
          parameter("filePath", "string", "value"),
          parameter("projectRelative", "integer", "value", true),
        ]),
        arity: { min: 2, max: 3 },
        rawArguments: "graphicsId, filePath (, projectRelative)",
      },
    ],
  },
  GSETFONT: {
    status: "documented",
    forms: [
      {
        ...expressionForm("GSETFONT", "integer", [
          parameter("graphicsId", "integer", "value"),
          parameter("fontName", "string", "value"),
          parameter("fontSize", "integer", "value"),
          parameter("fontStyle", "integer", "value", true),
        ]),
        arity: { min: 3, max: 4 },
      },
    ],
  },
  GDRAWTEXT: {
    status: "documented",
    forms: [
      expressionForm("GDRAWTEXT", "integer", [
        parameter("graphicsId", "integer", "value"),
        parameter("text", "string", "value"),
      ]),
      expressionForm("GDRAWTEXT", "integer", [
        parameter("graphicsId", "integer", "value"),
        parameter("text", "string", "value"),
        parameter("x", "integer", "value"),
        parameter("y", "integer", "value"),
      ]),
    ],
  },
  GGETTEXTSIZE: {
    status: "documented",
    forms: [
      {
        ...expressionForm("GGETTEXTSIZE", "integer", [
          parameter("text", "string", "value"),
          parameter("fontName", "string", "value"),
          parameter("fontSize", "integer", "value"),
          parameter("fontStyle", "integer", "value", true),
        ]),
        arity: { min: 3, max: 4 },
      },
    ],
  },
  PLAYSOUND: {
    status: "documented",
    forms: [
      {
        name: "PLAYSOUND",
        kind: "command",
        parameters: [
          parameter("mediaFile", "string", "value"),
          parameter("repeat", "integer", "value", true),
        ],
        returns: "none",
        arity: { min: 1, max: 2 },
        rawArguments: "mediaFile (, repeat)",
        syntax: ["PLAYSOUND mediaFile (, repeat)"],
      },
    ],
  },
  PRINT_IMG: {
    status: "documented",
    forms: [
      commandForm("PRINT_IMG", [
        parameter("spriteName", "string", "value"),
      ]),
      commandForm("PRINT_IMG", [
        parameter("spriteName", "string", "value"),
        parameter("width", "integer", "value"),
        parameter("height", "integer", "value"),
        parameter("yPosition", "integer", "value"),
      ]),
      commandForm("PRINT_IMG", [
        parameter("spriteName", "string", "value"),
        parameter("buttonSpriteName", "string", "value"),
        parameter("width", "integer", "value"),
        parameter("height", "integer", "value"),
        parameter("yPosition", "integer", "value"),
      ]),
      commandForm("PRINT_IMG", [
        parameter("spriteName", "string", "value"),
        parameter("buttonSpriteName", "string", "value"),
        parameter("mappingSpriteName", "string", "value"),
        parameter("width", "integer", "value"),
        parameter("height", "integer", "value"),
        parameter("yPosition", "integer", "value"),
      ]),
    ],
  },
  PRINT_RECT: {
    status: "documented",
    forms: [
      commandForm("PRINT_RECT", [parameter("width", "integer", "value")]),
      commandForm("PRINT_RECT", [
        parameter("x", "integer", "value"),
        parameter("y", "integer", "value"),
        parameter("width", "integer", "value"),
        parameter("height", "integer", "value"),
      ]),
    ],
  },
  PRINT_SPACE: {
    status: "documented",
    forms: [
      commandForm("PRINT_SPACE", [parameter("width", "integer", "value")]),
    ],
  },
  XML_GET: xmlGetSignature("XML_GET", false),
  XML_GET_BYNAME: xmlGetSignature("XML_GET_BYNAME", true),
  XML_SET: xmlSetSignature("XML_SET", false),
  XML_SET_BYNAME: xmlSetSignature("XML_SET_BYNAME", true),
  XML_REMOVENODE: xmlRemoveSignature("XML_REMOVENODE", false),
  XML_REMOVENODE_BYNAME: xmlRemoveSignature("XML_REMOVENODE_BYNAME", true),
  XML_REMOVEATTRIBUTE: xmlRemoveSignature("XML_REMOVEATTRIBUTE", false),
  XML_REMOVEATTRIBUTE_BYNAME: xmlRemoveSignature("XML_REMOVEATTRIBUTE_BYNAME", true),
  XML_ADDNODE: xmlAddSignature("XML_ADDNODE", false, false),
  XML_ADDNODE_BYNAME: xmlAddSignature("XML_ADDNODE_BYNAME", true, false),
  XML_ADDATTRIBUTE: xmlAddSignature("XML_ADDATTRIBUTE", false, true),
  XML_ADDATTRIBUTE_BYNAME: xmlAddSignature("XML_ADDATTRIBUTE_BYNAME", true, true),
  XML_REPLACE: xmlReplaceSignature("XML_REPLACE", false),
  XML_REPLACE_BYNAME: xmlReplaceSignature("XML_REPLACE_BYNAME", true),
  DT_CELL_GET: dataCellSignature("DT_CELL_GET", "integer"),
  DT_CELL_GETS: dataCellSignature("DT_CELL_GETS", "string"),
  DT_CELL_ISNULL: dataCellSignature("DT_CELL_ISNULL", "integer"),
  DT_CELL_SET: dataCellSignature("DT_CELL_SET", "integer", true),
  DT_COLUMN_ADD: {
    status: "documented",
    forms: [
      {
        name: "DT_COLUMN_ADD",
        kind: "expression",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("columnName", "string", "value"),
          parameter("type", "any", "value", true),
          parameter("nullable", "integer", "value", true),
        ],
        returns: "integer",
        arity: { min: 2, max: 4 },
        rawArguments: "string, string (, any, int)",
        syntax: ["int DT_COLUMN_ADD dataTableName, columnName(, type, nullable)"],
      },
      {
        name: "DT_COLUMN_ADD",
        kind: "command",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("columnName", "string", "value"),
          parameter("type", "any", "value", true),
          parameter("nullable", "integer", "value", true),
        ],
        returns: "none",
        arity: { min: 2, max: 4 },
        rawArguments: "string, string (, any, int)",
        syntax: ["DT_COLUMN_ADD dataTableName, columnName(, type, nullable)"],
      },
    ],
  },
  DT_COLUMN_NAMES: {
    status: "documented",
    forms: [
      {
        name: "DT_COLUMN_NAMES",
        kind: "expression",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("outputArray", "variable", "reference", true),
        ],
        returns: "integer",
        arity: { min: 1, max: 2 },
        rawArguments: "string (, ref string[])",
        syntax: ["int DT_COLUMN_NAMES dataTableName(, outputArray)"],
      },
    ],
  },
  DT_COLUMN_OPTIONS: {
    status: "documented",
    forms: [
      {
        name: "DT_COLUMN_OPTIONS",
        kind: "command",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("columnName", "string", "value"),
          parameter("option", "keyword", "value"),
          {
            ...parameter("optionValue", "any", "value"),
            variadic: true,
          },
        ],
        returns: "none",
        arity: { min: 4, max: null },
        rawArguments: "string, string, keyword, any([, keyword, any] ...)",
        syntax: [
          "DT_COLUMN_OPTIONS dataTableName, columnName, option, optionValue([, option, optionValue] ...)",
        ],
      },
    ],
  },
  DT_ROW_ADD: {
    status: "documented",
    forms: [
      {
        name: "DT_ROW_ADD",
        kind: "expression",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("columnName", "string", "value", true),
          {
            ...parameter("columnValue", "any", "value", true),
            variadic: true,
          },
        ],
        returns: "integer",
        arity: { min: 1, max: null },
        rawArguments: "string(, string, any) ...",
        syntax: [
          "int DT_ROW_ADD dataTableName(, columnName, columnValue) ...",
        ],
      },
      {
        name: "DT_ROW_ADD",
        kind: "expression",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("columnNames", "variable", "reference"),
          parameter("columnValues", "variable", "reference"),
          parameter("count", "integer", "value"),
        ],
        returns: "integer",
        arity: { min: 4, max: 4 },
        rawArguments: "string, ref string[], ref any[], int",
        syntax: [
          "int DT_ROW_ADD dataTableName, columnNames, columnValues, count",
        ],
      },
    ],
  },
  DT_ROW_REMOVE: {
    status: "documented",
    forms: [
      {
        name: "DT_ROW_REMOVE",
        kind: "expression",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("idValue", "integer", "value"),
        ],
        returns: "integer",
        arity: { min: 2, max: 2 },
        rawArguments: "string, int",
        syntax: ["int DT_ROW_REMOVE dataTableName, idValue"],
      },
      {
        name: "DT_ROW_REMOVE",
        kind: "expression",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("idValues", "variable", "reference"),
          parameter("count", "integer", "value"),
        ],
        returns: "integer",
        arity: { min: 3, max: 3 },
        rawArguments: "string, ref int[], int",
        syntax: ["int DT_ROW_REMOVE dataTableName, idValues, count"],
      },
    ],
  },
  DT_ROW_SET: {
    status: "documented",
    forms: [
      {
        name: "DT_ROW_SET",
        kind: "expression",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("idValue", "integer", "value"),
          parameter("columnName", "string", "value", true),
          { ...parameter("columnValue", "any", "value", true), variadic: true },
        ],
        returns: "integer",
        arity: { min: 2, max: null },
        rawArguments: "string, int(, string, any) ...",
        syntax: [
          "int DT_ROW_SET dataTableName, idValue(, columnName, columnValue) ...",
        ],
      },
      {
        name: "DT_ROW_SET",
        kind: "expression",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("idValue", "integer", "value"),
          parameter("columnNames", "variable", "reference"),
          parameter("columnValues", "variable", "reference"),
          parameter("count", "integer", "value"),
        ],
        returns: "integer",
        arity: { min: 5, max: 5 },
        rawArguments: "string, int, ref string[], ref any[], int",
        syntax: [
          "int DT_ROW_SET dataTableName, idValue, columnNames, columnValues, count",
        ],
      },
    ],
  },
  DT_SELECT: {
    status: "documented",
    forms: [
      {
        name: "DT_SELECT",
        kind: "expression",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("filterExpression", "string", "value", true),
          parameter("sortRule", "string", "value", true),
          parameter("output", "variable", "reference", true),
        ],
        returns: "integer",
        arity: { min: 1, max: 4 },
        rawArguments: "string (, string, string, ref int[])",
        syntax: [
          "int DT_SELECT dataTableName(, filterExpression, sortRule, output)",
        ],
      },
      {
        name: "DT_SELECT",
        kind: "command",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("filterExpression", "string", "value", true),
          parameter("sortRule", "string", "value", true),
          parameter("output", "variable", "reference", true),
        ],
        returns: "none",
        arity: { min: 1, max: 4 },
        rawArguments: "string (, string, string, ref int[])",
        syntax: ["DT_SELECT dataTableName(, filterExpression, sortRule, output)"],
      },
    ],
  },
  DT_TOXML: {
    status: "documented",
    forms: [
      {
        name: "DT_TOXML",
        kind: "expression",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("schemaOutput", "variable", "reference", true),
        ],
        returns: "string",
        arity: { min: 1, max: 2 },
        rawArguments: "string (, ref string[])",
        syntax: ["string DT_TOXML dataTableName(, schemaOutput)"],
      },
      {
        name: "DT_TOXML",
        kind: "command",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("schemaOutput", "variable", "reference", true),
        ],
        returns: "none",
        arity: { min: 1, max: 2 },
        rawArguments: "string (, ref string[])",
        syntax: ["DT_TOXML dataTableName(, schemaOutput)"],
      },
    ],
  },
  DT_FROMXML: {
    status: "documented",
    forms: [
      {
        name: "DT_FROMXML",
        kind: "expression",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("schemaXml", "string", "value"),
          parameter("dataXml", "string", "value"),
        ],
        returns: "integer",
        arity: { min: 3, max: 3 },
        rawArguments: "string, string, string",
        syntax: ["int DT_FROMXML dataTableName, schemaXml, dataXml"],
      },
      {
        name: "DT_FROMXML",
        kind: "command",
        parameters: [
          parameter("dataTableName", "string", "value"),
          parameter("schemaXml", "string", "value"),
          parameter("dataXml", "string", "value"),
        ],
        returns: "none",
        arity: { min: 3, max: 3 },
        rawArguments: "string, string, string",
        syntax: ["DT_FROMXML dataTableName, schemaXml, dataXml"],
      },
    ],
  },
  GETTIME: {
    status: "documented",
    forms: [
      {
        name: "GETTIME",
        kind: "command",
        parameters: [],
        returns: "none",
        arity: { min: 0, max: 0 },
        rawArguments: "none",
        syntax: ["GETTIME"],
      },
      {
        name: "GETTIME",
        kind: "expression",
        parameters: [],
        returns: "integer",
        arity: { min: 0, max: 0 },
        rawArguments: "none",
        syntax: ["int GETTIME()"],
      },
    ],
  },
  GETTIMES: expressionSignature("GETTIMES", "string"),
  ENUMFUNCBEGINSWITH: enumNameSignature("ENUMFUNCBEGINSWITH"),
  ENUMFUNCENDSWITH: enumNameSignature("ENUMFUNCENDSWITH"),
  ENUMFUNCWITH: enumNameSignature("ENUMFUNCWITH"),
  ENUMMACROBEGINSWITH: enumNameSignature("ENUMMACROBEGINSWITH"),
  ENUMMACROENDSWITH: enumNameSignature("ENUMMACROENDSWITH"),
  ENUMMACROWITH: enumNameSignature("ENUMMACROWITH"),
  ENUMVARBEGINSWITH: enumNameSignature("ENUMVARBEGINSWITH"),
  ENUMVARENDSWITH: enumNameSignature("ENUMVARENDSWITH"),
  ENUMVARWITH: enumNameSignature("ENUMVARWITH"),
  ENUMFILES: {
    status: "documented",
    forms: [
      {
        name: "ENUMFILES",
        kind: "expression",
        parameters: [
          parameter("directory", "string", "value"),
          parameter("pattern", "string", "value", true),
          parameter("recursive", "integer", "value", true),
          parameter("output", "variable", "reference", true),
        ],
        returns: "integer",
        arity: { min: 1, max: 4 },
        rawArguments: "directory (, pattern, recursive, ref string array)",
        syntax: [
          "int ENUMFILES(directory)",
          "int ENUMFILES(directory, pattern, recursive)",
          "int ENUMFILES(directory, pattern, recursive, output)",
        ],
      },
    ],
  },
  FIND_CHARADATA: {
    status: "documented",
    forms: [
      {
        name: "FIND_CHARADATA",
        kind: "expression",
        parameters: [parameter("pattern", "string", "value", true)],
        returns: "integer",
        arity: { min: 0, max: 1 },
        rawArguments: "pattern (optional; defaults to *)",
        syntax: ["int FIND_CHARADATA()", "int FIND_CHARADATA(pattern)"],
      },
    ],
  },
  FIND_VARDATA: {
    status: "documented",
    forms: [
      {
        name: "FIND_VARDATA",
        kind: "expression",
        parameters: [parameter("pattern", "string", "value", true)],
        returns: "integer",
        arity: { min: 0, max: 1 },
        rawArguments: "pattern (optional; defaults to *)",
        syntax: ["int FIND_VARDATA()", "int FIND_VARDATA(pattern)"],
      },
    ],
  },
  EXISTSOUND: {
    status: "documented",
    forms: [
      {
        name: "EXISTSOUND",
        kind: "command",
        parameters: [parameter("mediaFile", "string", "value")],
        returns: "none",
        arity: { min: 1, max: 1 },
        rawArguments: "string",
        syntax: ["EXISTSOUND mediaFile"],
      },
      {
        name: "EXISTSOUND",
        kind: "expression",
        parameters: [parameter("mediaFile", "string", "value")],
        returns: "integer",
        arity: { min: 1, max: 1 },
        rawArguments: "string",
        syntax: ["int EXISTSOUND(mediaFile)"],
      },
    ],
  },
  SAVENOS: {
    status: "documented",
    forms: [
      {
        name: "SAVENOS",
        kind: "command",
        parameters: [parameter("destination", "variable", "reference")],
        returns: "none",
        arity: { min: 1, max: 1 },
        rawArguments: "ref int",
        syntax: ["SAVENOS destination"],
      },
      {
        name: "SAVENOS",
        kind: "expression",
        parameters: [],
        returns: "integer",
        arity: { min: 0, max: 0 },
        rawArguments: "",
        syntax: ["int SAVENOS()"],
      },
    ],
  },
  PRINTCLENGTH: expressionSignature("PRINTCLENGTH", "integer"),
  STRDATA: {
    status: "documented",
    forms: [
      {
        name: "STRDATA",
        kind: "command",
        parameters: [parameter("destination", "variable", "reference", true)],
        returns: "none",
        arity: { min: 0, max: 1 },
        rawArguments: "[ref string]",
        syntax: ["STRDATA [destination]"],
      },
    ],
  },
  PRINTCPERLINE: {
    status: "documented",
    forms: [
      {
        name: "PRINTCPERLINE",
        kind: "command",
        parameters: [parameter("destination", "variable", "reference", true)],
        returns: "none",
        arity: { min: 0, max: 1 },
        rawArguments: "[ref int]",
        syntax: ["PRINTCPERLINE [destination]"],
      },
      {
        name: "PRINTCPERLINE",
        kind: "expression",
        parameters: [],
        returns: "integer",
        arity: { min: 0, max: 0 },
        rawArguments: "",
        syntax: ["int PRINTCPERLINE()"],
      },
    ],
  },
  PRINTC: printColumnSignature("PRINTC"),
  PRINTCD: printColumnSignature("PRINTCD"),
  PRINTCK: printColumnSignature("PRINTCK"),
  PRINTFORMC: printColumnSignature("PRINTFORMC", true),
  PRINTFORMCD: printColumnSignature("PRINTFORMCD", true),
  PRINTFORMCK: printColumnSignature("PRINTFORMCK", true),
  PRINTLC: printColumnSignature("PRINTLC"),
  PRINTLCD: printColumnSignature("PRINTLCD"),
  PRINTLCK: printColumnSignature("PRINTLCK"),
  PRINTFORMLC: printColumnSignature("PRINTFORMLC", true),
  PRINTFORMLCD: printColumnSignature("PRINTFORMLCD", true),
  PRINTFORMLCK: printColumnSignature("PRINTFORMLCK", true),
  SAVETEXT: commandExpressionSignature("SAVETEXT", [
    parameter("text", "string", "value"),
    parameter("destination", "any", "value"),
    parameter("forceSaveDirectory", "integer", "value", true),
    parameter("forceUtf8", "integer", "value", true),
  ]),
  LOADVAR: commandSignature("LOADVAR", [
    parameter("filename", "string", "value"),
  ]),
  SAVEVAR: commandSignature("SAVEVAR", [
    parameter("filename", "string", "value"),
    parameter("description", "string", "value"),
    parameter("variable", "variable", "reference", false, true),
  ]),
  OUTPUTLOG: {
    status: "documented",
    forms: [
      {
        name: "OUTPUTLOG",
        kind: "expression",
        parameters: [
          parameter("filename", "string", "value", true),
          parameter("hideInfo", "integer", "value", true),
        ],
        returns: "integer",
        arity: { min: 0, max: 2 },
        rawArguments: "(string, int)",
        syntax: [
          "int OUTPUTLOG()",
          "int OUTPUTLOG(filename)",
          "int OUTPUTLOG(filename, hideInfo)",
        ],
      },
    ],
  },
  CLEARBIT: bitCommandSignature("CLEARBIT"),
  INVERTBIT: bitCommandSignature("INVERTBIT"),
  SETBIT: bitCommandSignature("SETBIT"),
  SETCOLOR: colorCommandSignature("SETCOLOR"),
  SETBGCOLOR: colorCommandSignature("SETBGCOLOR"),
  SETCOLORBYNAME: namedColorCommandSignature("SETCOLORBYNAME"),
  SETBGCOLORBYNAME: namedColorCommandSignature("SETBGCOLORBYNAME"),
  FONTBOLD: commandSignature("FONTBOLD"),
  FONTITALIC: commandSignature("FONTITALIC"),
  FONTREGULAR: commandSignature("FONTREGULAR"),
  FONTSTYLE: optionalCommandSignature("FONTSTYLE", parameter("style", "integer", "value", true)),
  SETFONT: optionalCommandSignature("SETFONT", parameter("fontName", "string", "value", true)),
  CVARSET: {
    status: "documented",
    forms: [
      {
        name: "CVARSET",
        kind: "command",
        parameters: [
          parameter("characterVariable", "variable", "reference"),
          parameter("index", "any", "value", true),
          parameter("value", "any", "value", true),
          parameter("startSlot", "integer", "value", true),
          parameter("endSlot", "integer", "value", true),
        ],
        returns: "none",
        arity: { min: 1, max: 5 },
        rawArguments: "charaVariable (, index, value, startSlot, endSlot)",
        syntax: [
          "CVARSET charaVariable",
          "CVARSET charaVariable, index, value",
          "CVARSET charaVariable, index, value, startSlot, endSlot",
        ],
      },
    ],
  },
  SPLIT: {
    status: "documented",
    forms: [
      {
        name: "SPLIT",
        kind: "command",
        parameters: [
          parameter("value", "string", "value"),
          parameter("separator", "string", "value"),
          parameter("destination", "variable", "reference"),
          parameter("count", "variable", "reference", true),
        ],
        returns: "none",
        arity: { min: 3, max: 4 },
        rawArguments: "string, string, ref string[] (, ref int)",
        syntax: [
          "SPLIT value, separator, destination",
          "SPLIT value, separator, destination, count",
        ],
      },
    ],
  },
  STRJOIN: {
    status: "documented",
    forms: [
      {
        name: "STRJOIN",
        kind: "expression",
        parameters: [
          parameter("source", "variable", "reference"),
          parameter("separator", "string", "value", true),
          parameter("startIndex", "integer", "value", true),
          parameter("joinCount", "integer", "value", true),
        ],
        returns: "string",
        arity: { min: 1, max: 4 },
        rawArguments: "ref any[] (, string, int, int)",
        syntax: ["string STRJOIN(source (, separator, startIndex, joinCount))"],
      },
    ],
  },
  MAP_GETKEYS: {
    status: "documented",
    forms: [
      {
        name: "MAP_GETKEYS",
        kind: "expression",
        parameters: [parameter("mapName", "string", "value")],
        returns: "string",
        arity: { min: 1, max: 1 },
        rawArguments: "string",
        syntax: ["string MAP_GETKEYS(mapName)"],
      },
      {
        name: "MAP_GETKEYS",
        kind: "expression",
        parameters: [
          parameter("mapName", "string", "value"),
          parameter("doOutput", "integer", "value"),
        ],
        returns: "string",
        arity: { min: 2, max: 2 },
        rawArguments: "string, int",
        syntax: ["string MAP_GETKEYS(mapName, doOutput)"],
      },
      {
        name: "MAP_GETKEYS",
        kind: "expression",
        parameters: [
          parameter("mapName", "string", "value"),
          parameter("output", "variable", "reference"),
          parameter("doOutput", "integer", "value"),
        ],
        returns: "string",
        arity: { min: 3, max: 3 },
        rawArguments: "string, ref string[], int",
        syntax: ["string MAP_GETKEYS(mapName, output, doOutput)"],
      },
    ],
  },
  REGEXPMATCH: {
    status: "documented",
    forms: [
      {
        name: "REGEXPMATCH",
        kind: "expression",
        parameters: [
          parameter("source", "string", "value"),
          parameter("pattern", "string", "value"),
          parameter("output", "integer", "value", true),
        ],
        returns: "integer",
        arity: { min: 2, max: 3 },
        rawArguments: "string, string (, int)",
        syntax: ["int REGEXPMATCH(source, pattern (, output))"],
      },
      {
        name: "REGEXPMATCH",
        kind: "expression",
        parameters: [
          parameter("source", "string", "value"),
          parameter("pattern", "string", "value"),
          parameter("groupCount", "variable", "reference"),
          parameter("matches", "variable", "reference"),
        ],
        returns: "integer",
        arity: { min: 4, max: 4 },
        rawArguments: "string, string, ref int, ref string[]",
        syntax: ["int REGEXPMATCH(source, pattern, groupCount, matches)"],
      },
    ],
  },
  ARRAYMSORTEX: {
    status: "documented",
    forms: [
      {
        name: "ARRAYMSORTEX",
        kind: "expression",
        parameters: [
          parameter("keyName", "string", "value"),
          parameter("arrayNames", "variable", "reference"),
          parameter("ascending", "integer", "value", true),
          parameter("fixedLength", "integer", "value", true),
        ],
        returns: "integer",
        arity: { min: 2, max: 4 },
        rawArguments: "string, ref string[] (, int, int)",
        syntax: [
          "int ARRAYMSORTEX(keyName, arrayNames)",
          "int ARRAYMSORTEX(keyName, arrayNames, ascending, fixedLength)",
        ],
      },
      {
        name: "ARRAYMSORTEX",
        kind: "expression",
        parameters: [
          parameter("keyArray", "variable", "reference"),
          parameter("arrayNames", "variable", "reference"),
          parameter("ascending", "integer", "value", true),
          parameter("fixedLength", "integer", "value", true),
        ],
        returns: "integer",
        arity: { min: 2, max: 4 },
        rawArguments: "ref int[], ref string[] (, int, int)",
        syntax: [
          "int ARRAYMSORTEX(keyArray, arrayNames)",
          "int ARRAYMSORTEX(keyArray, arrayNames, ascending, fixedLength)",
        ],
      },
    ],
  },
  SUMARRAY: arrayAggregateSignature("SUMARRAY"),
  SUMCARRAY: arrayAggregateSignature("SUMCARRAY"),
  MAXARRAY: arrayAggregateSignature("MAXARRAY"),
  MAXCARRAY: arrayAggregateSignature("MAXCARRAY"),
  MINARRAY: arrayAggregateSignature("MINARRAY"),
  MINCARRAY: arrayAggregateSignature("MINCARRAY"),
  MATCH: arrayCountSignature("MATCH", false),
  CMATCH: arrayCountSignature("CMATCH", false),
  INRANGEARRAY: arrayCountSignature("INRANGEARRAY", true),
  INRANGECARRAY: arrayCountSignature("INRANGECARRAY", true),
  FINDCHARA: characterFindSignature("FINDCHARA"),
  FINDLASTCHARA: characterFindSignature("FINDLASTCHARA"),
  FINDELEMENT: arrayFindSignature("FINDELEMENT"),
  FINDLASTELEMENT: arrayFindSignature("FINDLASTELEMENT"),
  REF: {
    status: "documented",
    forms: [
      {
        name: "REF",
        kind: "command",
        parameters: [
          parameter("alias", "variable", "reference"),
          parameter("source", "variable", "reference"),
        ],
        returns: "none",
        arity: { min: 2, max: 2 },
        rawArguments: "refAlias, target",
        syntax: ["REF refAlias, target"],
      },
    ],
  },
  REFBYNAME: {
    status: "documented",
    forms: [
      {
        name: "REFBYNAME",
        kind: "command",
        parameters: [
          parameter("alias", "variable", "reference"),
          parameter("sourceName", "string", "value"),
        ],
        returns: "none",
        arity: { min: 2, max: 2 },
        rawArguments: "refAlias, nameExpr",
        syntax: ["REFBYNAME refAlias, nameExpr"],
      },
    ],
  },
  SETVAR: {
    status: "documented",
    forms: [
      {
        name: "SETVAR",
        kind: "command",
        parameters: [
          parameter("variableName", "string", "value"),
          parameter("value", "any", "value"),
        ],
        returns: "none",
        arity: { min: 2, max: 2 },
        rawArguments: "variableName, value",
        syntax: ["SETVAR variableName, value"],
      },
      {
        name: "SETVAR",
        kind: "expression",
        parameters: [
          parameter("variableName", "string", "value"),
          parameter("value", "any", "value"),
        ],
        returns: "integer",
        arity: { min: 2, max: 2 },
        rawArguments: "variableName, value",
        syntax: ["int SETVAR(variableName, value)"],
      },
    ],
  },
  AWAIT: {
    status: "documented",
    forms: [
      {
        name: "AWAIT",
        kind: "command",
        parameters: [parameter("milliseconds", "integer", "value", true)],
        returns: "none",
        arity: { min: 0, max: 1 },
        rawArguments: "milliseconds (optional)",
        syntax: ["AWAIT", "AWAIT milliseconds"],
      },
    ],
  },
  ALIGNMENT: {
    status: "documented",
    forms: [
      {
        name: "ALIGNMENT",
        kind: "command",
        parameters: [parameter("alignment", "keyword", "value")],
        returns: "none",
        arity: { min: 1, max: 1 },
        rawArguments: "LEFT | CENTER | RIGHT",
        syntax: ["ALIGNMENT LEFT", "ALIGNMENT CENTER", "ALIGNMENT RIGHT"],
      },
    ],
  },
  CALLSHARP: {
    status: "documented",
    forms: [
      {
        name: "CALLSHARP",
        kind: "command",
        parameters: [
          parameter("method", "function", "name"),
          parameter("arguments", "any", "value", true, true),
        ],
        returns: "none",
        arity: { min: 1, max: null },
        rawArguments: "plugin method call",
        syntax: [
          "CALLSHARP PluginMethod(arg, ...)",
          "CALLSHARP PluginMethod[subName, ...](arg, ...)",
        ],
      },
    ],
  },
  CSVCALLNAME: csvStringSignature("CSVCALLNAME"),
  CSVABL: csvStatusSignature("CSVABL"),
  CSVBASE: csvStatusSignature("CSVBASE"),
  CSVCFLAG: csvStatusSignature("CSVCFLAG"),
  CSVCSTR: csvStatusSignature("CSVCSTR", "string"),
  CSVEQUIP: csvStatusSignature("CSVEQUIP"),
  CSVEXP: csvStatusSignature("CSVEXP"),
  CSVJUEL: csvStatusSignature("CSVJUEL"),
  CSVMASTERNAME: csvStringSignature("CSVMASTERNAME"),
  CSVMARK: csvStatusSignature("CSVMARK"),
  CSVNAME: csvStringSignature("CSVNAME"),
  CSVNICKNAME: csvStringSignature("CSVNICKNAME"),
  CSVRELATION: csvStatusSignature("CSVRELATION"),
  CSVTALENT: csvStatusSignature("CSVTALENT"),
  CURRENTALIGN: {
    status: "documented",
    forms: [
      {
        name: "CURRENTALIGN",
        kind: "expression",
        parameters: [],
        returns: "string",
        arity: { min: 0, max: 0 },
        rawArguments: "none",
        syntax: ["string CURRENTALIGN()"],
      },
    ],
  },
  ENCODETOUNI: {
    status: "documented",
    forms: [
      {
        name: "ENCODETOUNI",
        kind: "command",
        parameters: [parameter("string", "string", "value", true)],
        returns: "none",
        arity: { min: 0, max: 1 },
        rawArguments: "formed string (optional)",
        syntax: ["ENCODETOUNI formedString"],
      },
      {
        name: "ENCODETOUNI",
        kind: "expression",
        parameters: [
          parameter("string", "string", "value"),
          parameter("position", "integer", "value", true),
        ],
        returns: "integer",
        arity: { min: 1, max: 2 },
        rawArguments: "string (, position)",
        syntax: ["int ENCODETOUNI(string (, position))"],
      },
    ],
  },
  GETBIT: expressionSignature("GETBIT", "integer", [
    parameter("value", "integer", "value"),
    parameter("bitIndex", "integer", "value"),
  ]),
  GETNUM: {
    status: "documented",
    forms: [
      {
        name: "GETNUM",
        kind: "expression",
        parameters: [
          parameter("variable", "variable", "reference"),
          parameter("keyName", "string", "value"),
          parameter("dimension", "integer", "value", true),
        ],
        returns: "integer",
        arity: { min: 2, max: 3 },
        rawArguments: "variable, keyName (, dimension)",
        syntax: ["int GETNUM(variable, keyName (, dimension))"],
      },
    ],
  },
  INPUT: inputSignature("INPUT"),
  INPUTS: inputSignature("INPUTS"),
  BINPUT: inputSignature("BINPUT"),
  BINPUTS: inputSignature("BINPUTS"),
  ONEBINPUT: inputSignature("ONEBINPUT"),
  ONEBINPUTS: inputSignature("ONEBINPUTS"),
  SKIPDISP: commandSignature("SKIPDISP", [
    parameter("enabled", "integer", "value"),
  ]),
  NOSKIP: commandSignature("NOSKIP"),
  ENDNOSKIP: commandSignature("ENDNOSKIP"),
  ISSKIP: expressionSignature("ISSKIP", "integer"),
  POWER: {
    status: "documented",
    forms: [
      {
        name: "POWER",
        kind: "command",
        parameters: [
          parameter("target", "variable", "reference"),
          parameter("base", "integer", "value"),
          parameter("exponent", "integer", "value"),
        ],
        returns: "none",
        arity: { min: 3, max: 3 },
        rawArguments: "integerVariable, int, int",
        syntax: ["POWER integerVariable, base, exponent"],
      },
      {
        name: "POWER",
        kind: "expression",
        parameters: [
          parameter("base", "integer", "value"),
          parameter("exponent", "integer", "value"),
        ],
        returns: "integer",
        arity: { min: 2, max: 2 },
        rawArguments: "int, int",
        syntax: ["int POWER(base, exponent)"],
      },
    ],
  },
  ...Object.fromEntries(
    ["STRLENS", "STRLENSU"].map((name) => [
      name,
      expressionSignature(name, "integer", [parameter("string", "string", "value")]),
    ]),
  ),
  ...Object.fromEntries(
    ["STRLEN", "STRLENFORM", "STRLENU", "STRLENFORMU"].map((name) => [
      name,
      {
        status: "documented",
        forms: [
          {
            name,
            kind: "command",
            parameters: [parameter("string", "string", "value", true)],
            returns: "none",
            arity: { min: 0, max: 1 },
            rawArguments: "string (optional)",
            syntax: [`${name} string`],
          },
        ],
      },
    ]),
  ),
  STRFIND: stringFindSignature("STRFIND"),
  STRFINDU: stringFindSignature("STRFINDU"),
  SUBSTRING: substringSignature("SUBSTRING"),
  SUBSTRINGU: substringSignature("SUBSTRINGU"),
  TOSTR: {
    status: "documented",
    forms: [
      {
        name: "TOSTR",
        kind: "expression",
        parameters: [
          parameter("value", "integer", "value"),
          parameter("format", "string", "value", true),
        ],
        returns: "string",
        arity: { min: 1, max: 2 },
        rawArguments: "int (, format)",
        syntax: ["string TOSTR(int, option)"],
      },
    ],
  },
  UNICODE: {
    status: "documented",
    forms: [
      {
        name: "UNICODE",
        kind: "expression",
        parameters: [parameter("codePoint", "integer", "value")],
        returns: "string",
        arity: { min: 1, max: 1 },
        rawArguments: "int",
        syntax: ["string UNICODE(codePoint)"],
      },
    ],
  },
  UNICODEBYTE: {
    status: "documented",
    forms: [
      {
        name: "UNICODEBYTE",
        kind: "expression",
        parameters: [parameter("string", "string", "value")],
        returns: "integer",
        arity: { min: 1, max: 1 },
        rawArguments: "string",
        syntax: ["int UNICODEBYTE(string)"],
      },
    ],
  },
  VARSET: {
    status: "documented",
    forms: [
      {
        name: "VARSET",
        kind: "command",
        parameters: [
          parameter("variable", "variable", "reference"),
          parameter("value", "any", "value", true),
          parameter("startIndex", "integer", "value", true),
          parameter("endIndex", "integer", "value", true),
        ],
        returns: "none",
        arity: { min: 1, max: 4 },
        rawArguments: "variable (, value, startIndex, endIndex)",
        syntax: ["VARSET variableName(, value, startIndex, endIndex)"],
      },
    ],
  },
  VARSIZE: {
    status: "documented",
    forms: [
      {
        name: "VARSIZE",
        kind: "command",
        parameters: [parameter("variable", "variable", "reference")],
        returns: "none",
        arity: { min: 1, max: 1 },
        rawArguments: "variable",
        syntax: ["VARSIZE variableName"],
      },
      {
        name: "VARSIZE",
        kind: "expression",
        parameters: [
          parameter("variableName", "string", "value"),
          parameter("dimension", "integer", "value", true),
        ],
        returns: "integer",
        arity: { min: 1, max: 2 },
        rawArguments: "string (, dimension)",
        syntax: ['int VARSIZE("variableName" (, dimension))'],
      },
    ],
  },
};

export { signatureOverrides };

