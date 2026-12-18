function bitCommandSignature(name) {
  return {
    status: "documented",
    forms: [
      {
        name,
        kind: "command",
        parameters: [
          parameter("target", "variable", "reference"),
          parameter("bit", "integer", "value", false, true),
        ],
        returns: "none",
        arity: { min: 2, max: null },
        rawArguments: "ref int, int (, int...)",
        syntax: [`${name} target, bitIndex(, bitIndex...)`],
      },
    ],
  };
}

function colorCommandSignature(name) {
  return {
    status: "documented",
    forms: [
      {
        name,
        kind: "command",
        parameters: [
          parameter("red", "integer", "value"),
          parameter("green", "integer", "value"),
          parameter("blue", "integer", "value"),
        ],
        returns: "none",
        arity: { min: 3, max: 3 },
        rawArguments: "int, int, int",
        syntax: [`${name} red, green, blue`],
      },
      {
        name,
        kind: "command",
        parameters: [parameter("rgb", "integer", "value")],
        returns: "none",
        arity: { min: 1, max: 1 },
        rawArguments: "int",
        syntax: [`${name} rgb`],
      },
    ],
  };
}

function namedColorCommandSignature(name) {
  return {
    status: "documented",
    forms: [
      {
        name,
        kind: "command",
        parameters: [parameter("colorName", "keyword", "value")],
        returns: "none",
        arity: { min: 1, max: 1 },
        rawArguments: "KnownColor",
        syntax: [`${name} colorName`],
      },
    ],
  };
}

function enumNameSignature(name) {
  const parameters = [
    parameter("keyword", "string", "value"),
    parameter("output", "variable", "reference", true),
  ];
  return {
    status: "documented",
    forms: [
      {
        name,
        kind: "command",
        parameters,
        returns: "none",
        arity: { min: 1, max: 2 },
        rawArguments: "string (, ref string[])",
        syntax: [`${name} keyword (, output)`],
      },
      {
        name,
        kind: "expression",
        parameters,
        returns: "integer",
        arity: { min: 1, max: 2 },
        rawArguments: "string (, ref string[])",
        syntax: [`int ${name}(keyword (, output))`],
      },
    ],
  };
}

function xmlGetSignature(name, byName) {
  const source = parameter("xml", byName ? "string" : "any", "value");
  const xpath = parameter("xpath", "string", "value");
  const outputStyle = parameter("outputStyle", "integer", "value", true);
  return {
    status: "documented",
    forms: [
      {
        name,
        kind: "expression",
        parameters: [
          source,
          xpath,
          parameter("doOutput", "integer", "value", true),
          outputStyle,
        ],
        returns: "integer",
        arity: { min: 2, max: 4 },
        rawArguments: "xml, xpath (, doOutput, outputStyle)",
        syntax: [`int ${name}(xml, xpath (, doOutput, outputStyle))`],
      },
      {
        name,
        kind: "expression",
        parameters: [
          source,
          xpath,
          parameter("output", "string", "reference"),
          outputStyle,
        ],
        returns: "integer",
        arity: { min: 3, max: 4 },
        rawArguments: "xml, xpath, ref string[] (, outputStyle)",
        syntax: [`int ${name}(xml, xpath, ref output (, outputStyle))`],
      },
    ],
  };
}

function xmlSetSignature(name, byName) {
  const sources = byName
    ? [parameter("xml", "string", "value")]
    : [
        parameter("xml", "integer", "value"),
        parameter("xml", "string", "reference"),
      ];
  return {
    status: "documented",
    forms: sources.map((source) => ({
        name,
        kind: "expression",
        parameters: [
          source,
          parameter("xpath", "string", "value"),
          parameter("value", "string", "value"),
          parameter("setAll", "integer", "value", true),
          parameter("outputType", "integer", "value", true),
        ],
        returns: "integer",
        arity: { min: 3, max: 5 },
        rawArguments: "xml, xpath, value (, setAll, outputType)",
        syntax: [`int ${name}(xml, xpath, value (, setAll, outputType))`],
      })),
  };
}

function xmlRemoveSignature(name, byName) {
  const sources = byName
    ? [parameter("xml", "string", "value")]
    : [parameter("xml", "integer", "value"), parameter("xml", "string", "reference")];
  return {
    status: "documented",
    forms: sources.map((source) => ({
      name,
      kind: "expression",
      parameters: [
        source,
        parameter("xpath", "string", "value"),
        parameter("setAll", "integer", "value", true),
      ],
      returns: "integer",
      arity: { min: 2, max: 3 },
      rawArguments: "xml, xpath (, setAll)",
      syntax: [`int ${name}(xml, xpath (, setAll))`],
    })),
  };
}

function xmlAddSignature(name, byName, attribute) {
  const sources = byName
    ? [parameter("xml", "string", "value")]
    : [parameter("xml", "integer", "value"), parameter("xml", "string", "reference")];
  return {
    status: "documented",
    forms: sources.map((source) => ({
      name,
      kind: "expression",
      parameters: [
        source,
        parameter("xpath", "string", "value"),
        parameter(attribute ? "attributeName" : "nodeXml", "string", "value"),
        ...(attribute
          ? [parameter("attributeValue", "string", "value", true)]
          : []),
        parameter("method", "integer", "value", true),
        parameter("setAll", "integer", "value", true),
      ],
      returns: "integer",
      arity: { min: 3, max: attribute ? 6 : 5 },
      rawArguments: attribute
        ? "xml, xpath, attributeName (, attributeValue, method, setAll)"
        : "xml, xpath, nodeXml (, method, setAll)",
      syntax: [
        attribute
          ? `int ${name}(xml, xpath, attributeName (, attributeValue, method, setAll))`
          : `int ${name}(xml, xpath, nodeXml (, method, setAll))`,
      ],
    })),
  };
}

function xmlReplaceSignature(name, byName) {
  const xpathForms = (
    byName
      ? [parameter("xml", "string", "value")]
      : [parameter("xml", "integer", "value"), parameter("xml", "string", "reference")]
  ).map((source) => ({
    name,
    kind: "expression",
    parameters: [
      source,
      parameter("xpath", "string", "value"),
      parameter("replacementXml", "string", "value"),
      parameter("setAll", "integer", "value", true),
    ],
    returns: "integer",
    arity: { min: 3, max: 4 },
    rawArguments: "xml, xpath, replacementXml (, setAll)",
    syntax: [`int ${name}(xml, xpath, replacementXml (, setAll))`],
  }));
  if (!byName) {
    xpathForms.unshift({
      name,
      kind: "expression",
      parameters: [
        parameter("xml", "any", "value"),
        parameter("replacementXml", "string", "value"),
      ],
      returns: "integer",
      arity: { min: 2, max: 2 },
      rawArguments: "xml, replacementXml",
      syntax: [`int ${name}(xml, replacementXml)`],
    });
  }
  return { status: "documented", forms: xpathForms };
}

function form(name, kind, rawArguments, rawResult, syntax) {
  const parameters = parametersOf(rawArguments);
  const variadic = parameters.some((parameter) => parameter.variadic);
  return {
    name,
    kind,
    parameters,
    returns: valueType(rawResult),
    arity: {
      min: parameters.filter((parameter) => !parameter.optional).length,
      max: variadic ? null : parameters.length,
    },
    rawArguments: rawArguments || "none",
    syntax,
  };
}

function parametersOf(raw) {
  const text = raw.replaceAll("`", "").trim();
  if (!text || /^(?:none|no arguments?)$/i.test(text)) return [];
  const simple = text.match(
    /^([A-Za-z][A-Za-z0-9_]*)(?:\s*\(\s*,?\s*([A-Za-z][A-Za-z0-9_]*)\s*,?\s*([A-Za-z][A-Za-z0-9_]*)?\s*\))?$/,
  );
  if (simple) {
    const names = simple.slice(1).filter(Boolean);
    return names.map((parameterName, index) =>
      parameter(
        parameterName,
        inferredType(parameterName),
        inferredMode(parameterName),
        index > 0,
      ),
    );
  }
  const tokens = [
    ...text.matchAll(
      /\b(any|int(?:eger)?|str(?:ing)?|variable|array|keyword|function|plugin|method|expression|value)\b/gi,
    ),
  ];
  if (!tokens.length) {
    return [
      {
        name: "argument",
        type: "any",
        mode: "value",
        optional: false,
        variadic: /\.\.\./.test(text),
      },
    ];
  }
  return tokens.map((match, index) => {
    const token = match[1].toLowerCase();
    const type = valueType(token);
    return parameter(
      `arg${index + 1}`,
      type,
      type === "variable" ? "reference" : type === "function" ? "name" : "value",
      index > 0 && /(?:\[,|\(,|optional)/i.test(text),
      index === tokens.length - 1 && /\.\.\./.test(text),
    );
  });
}

function parameter(name, type, mode, optional = false, variadic = false) {
  return { name, type, mode, optional, variadic };
}

function inputSignature(name) {
  const string = name.endsWith("S");
  return {
    status: "documented",
    forms: [
      {
        name,
        kind: "command",
        parameters: [
          parameter("default", string ? "string" : "integer", "value", true),
          parameter("canClick", "integer", "value", true),
          parameter("allowSkip", "integer", "value", true),
        ],
        returns: "none",
        arity: { min: 0, max: 3 },
        rawArguments: "default (, canClick, allowSkip)",
        syntax: [`${name} defaultValue, canClick, allowSkip`],
      },
    ],
  };
}

function commandSignature(name, parameters = []) {
  return {
    status: "documented",
    forms: [commandForm(name, parameters)],
  };
}

function commandForm(name, parameters = []) {
  const argumentsText = parameters.map(({ name }) => name).join(", ");
  return {
    name,
    kind: "command",
    parameters,
    returns: "none",
    arity: {
      min: parameters.filter(({ optional }) => !optional).length,
      max: parameters.some(({ variadic }) => variadic) ? null : parameters.length,
    },
    rawArguments: argumentsText || "none",
    syntax: [argumentsText ? `${name} ${argumentsText}` : name],
  };
}

function printColumnSignature(name, form = false) {
  return {
    status: "documented",
    forms: [
      {
        name,
        kind: "command",
        parameters: [parameter(form ? "form" : "text", "string", "value", true)],
        returns: "none",
        arity: { min: 0, max: 1 },
        rawArguments: form ? "form string" : "text",
        syntax: [`${name} ${form ? "form" : "text"}`],
      },
    ],
  };
}

function optionalCommandSignature(name, argument) {
  return {
    status: "documented",
    forms: [
      {
        name,
        kind: "command",
        parameters: [argument],
        returns: "none",
        arity: { min: 0, max: 1 },
        rawArguments: `(${argument.name})`,
        syntax: [`${name} ${argument.name}`],
      },
    ],
  };
}

function expressionSignature(name, returns, parameters = []) {
  return {
    status: "documented",
    forms: [expressionForm(name, returns, parameters)],
  };
}

function commandExpressionSignature(name, parameters = []) {
  return commandAndExpressionSignature(name, "integer", parameters);
}

function commandAndExpressionSignature(name, returns, parameters = []) {
  return {
    status: "documented",
    forms: [
      commandForm(name, parameters),
      expressionForm(name, returns, parameters),
    ],
  };
}

function expressionForm(name, returns, parameters = []) {
  const argumentsText = parameters.map(({ name }) => name).join(", ");
  return {
    name,
    kind: "expression",
    parameters,
    returns,
    arity: {
      min: parameters.filter(({ optional }) => !optional).length,
      max: parameters.some(({ variadic }) => variadic) ? null : parameters.length,
    },
    rawArguments: argumentsText || "none",
    syntax: [`${name}(${argumentsText})`],
  };
}

function dataCellSignature(name, returns, set = false) {
  const parameters = [
    parameter("dataTableName", "string", "value"),
    parameter("row", "integer", "value"),
    parameter("columnName", "string", "value"),
  ];
  if (set) parameters.push(parameter("value", "any", "value", true));
  parameters.push(parameter("asId", "integer", "value", true));
  return {
    status: "documented",
    forms: [
      {
        name,
        kind: "expression",
        parameters,
        returns,
        arity: { min: 3, max: set ? 5 : 4 },
        rawArguments: set
          ? "string, int, string (, any, int)"
          : "string, int, string (, int)",
        syntax: [
          `${returns} ${name} dataTableName, row, columnName${
            set ? "(, value, asId)" : "(, asId)"
          }`,
        ],
      },
    ],
  };
}

function arrayAggregateSignature(name) {
  const parameters = [
    parameter("array", "variable", "reference"),
    parameter("start", "integer", "value", true),
    parameter("end", "integer", "value", true),
  ];
  const expression = {
    name,
    kind: "expression",
    parameters,
    returns: "integer",
    arity: { min: 1, max: 3 },
    rawArguments: "array (, start, end)",
    syntax: [`int ${name}(array (, start, end))`],
  };
  return {
    status: "documented",
    forms: [
      {
        ...expression,
        kind: "command",
        returns: "none",
        syntax: [`${name} array (, start, end)`],
      },
      expression,
    ],
  };
}

function arrayCountSignature(name, inRange) {
  const parameters = [
    parameter("array", "variable", "reference"),
    parameter(inRange ? "minimum" : "value", inRange ? "integer" : "any", "value"),
    ...(inRange ? [parameter("maximum", "integer", "value")] : []),
    parameter("start", "integer", "value", true),
    parameter("end", "integer", "value", true),
  ];
  const required = inRange ? 3 : 2;
  const rawArguments = inRange
    ? "array, minimum, maximum (, start, end)"
    : "array, value (, start, end)";
  const expression = {
    name,
    kind: "expression",
    parameters,
    returns: "integer",
    arity: { min: required, max: required + 2 },
    rawArguments,
    syntax: [`int ${name}(${rawArguments})`],
  };
  return {
    status: "documented",
    forms: [
      {
        ...expression,
        kind: "command",
        returns: "none",
        syntax: [`${name} ${rawArguments}`],
      },
      expression,
    ],
  };
}

function characterFindSignature(name) {
  const parameters = [
    parameter("characterVariable", "variable", "reference"),
    parameter("value", "any", "value"),
    parameter("start", "integer", "value", true),
    parameter("end", "integer", "value", true),
  ];
  const expression = {
    name,
    kind: "expression",
    parameters,
    returns: "integer",
    arity: { min: 2, max: 4 },
    rawArguments: "characterVariable, value (, start, end)",
    syntax: [`int ${name}(characterVariable, value (, start, end))`],
  };
  return {
    status: "documented",
    forms: [
      {
        ...expression,
        kind: "command",
        returns: "none",
        syntax: [`${name} characterVariable, value (, start, end)`],
      },
      expression,
    ],
  };
}

function arrayFindSignature(name) {
  return {
    status: "documented",
    forms: [
      {
        name,
        kind: "expression",
        parameters: [
          parameter("array", "variable", "reference"),
          parameter("value", "any", "value"),
          parameter("start", "integer", "value", true),
          parameter("end", "integer", "value", true),
          parameter("completeMatch", "integer", "value", true),
        ],
        returns: "integer",
        arity: { min: 2, max: 5 },
        rawArguments: "array, value (, start, end, completeMatch)",
        syntax: [`int ${name}(array, value (, start, end, completeMatch))`],
      },
    ],
  };
}

function stringFindSignature(name) {
  const parameters = [
    parameter("string", "string", "value"),
    parameter("searchWord", "string", "value"),
    parameter("startPosition", "integer", "value", true),
  ];
  return {
    status: "documented",
    forms: [
      {
        name,
        kind: "expression",
        parameters,
        returns: "integer",
        arity: { min: 2, max: 3 },
        rawArguments: "string, searchWord (, startPosition)",
        syntax: [`int ${name}(string, searchWord (, startPosition))`],
      },
    ],
  };
}

function substringSignature(name) {
  const parameters = [
    parameter("string", "string", "value"),
    parameter("startPosition", "integer", "value", true),
    parameter("length", "integer", "value", true),
  ];
  return {
    status: "documented",
    forms: [
      {
        name,
        kind: "expression",
        parameters,
        returns: "string",
        arity: { min: 1, max: 3 },
        rawArguments: "string (, startPosition, length)",
        syntax: [`string ${name}(string (, startPosition, length))`],
      },
    ],
  };
}

function csvStringSignature(name) {
  const parameters = [
    parameter("charaNo", "integer", "value"),
    parameter("isSp", "integer", "value", true),
  ];
  return {
    status: "documented",
    forms: [
      {
        name,
        kind: "command",
        parameters,
        returns: "none",
        arity: { min: 1, max: 2 },
        rawArguments: "charaNo (, isSp)",
        syntax: [`${name} charaNo (, isSp)`],
      },
      {
        name,
        kind: "expression",
        parameters,
        returns: "string",
        arity: { min: 1, max: 2 },
        rawArguments: "charaNo (, isSp)",
        syntax: [`string ${name}(charaNo (, isSp))`],
      },
    ],
  };
}

function csvStatusSignature(name, returns = "integer") {
  const parameters = [
    parameter("charaNo", "integer", "value"),
    parameter("index", "integer", "value"),
    parameter("isSp", "integer", "value", true),
  ];
  return {
    status: "documented",
    forms: [
      {
        name,
        kind: "command",
        parameters,
        returns: "none",
        arity: { min: 2, max: 3 },
        rawArguments: "charaNo, index (, isSp)",
        syntax: [`${name} charaNo, index (, isSp)`],
      },
      {
        name,
        kind: "expression",
        parameters,
        returns,
        arity: { min: 2, max: 3 },
        rawArguments: "charaNo, index (, isSp)",
        syntax: [`${returns === "string" ? "string" : "int"} ${name}(charaNo, index (, isSp))`],
      },
    ],
  };
}

function inferredType(name) {
  if (/^(?:int|integer|number)$/i.test(name)) return "integer";
  if (/^(?:default|canClick|allowSkip|startIndex|endIndex|charaNo)$/i.test(name)) return "integer";
  if (/^(?:variable|variableName)$/i.test(name)) return "variable";
  if (/^(?:method|function)$/i.test(name)) return "function";
  if (/^(?:str|string|text)$/i.test(name)) return "string";
  return "any";
}

function inferredMode(name) {
  const type = inferredType(name);
  if (type === "variable") return "reference";
  if (type === "function") return "name";
  return "value";
}

function valueType(value) {
  const normalized = String(value).replaceAll("`", "").trim().toLowerCase();
  if (!normalized || normalized === "none") return "none";
  if (/^(?:int|integer)$/.test(normalized)) return "integer";
  if (/^(?:str|string)$/.test(normalized)) return "string";
  if (normalized.includes("variable") || normalized.includes("array")) return "variable";
  if (normalized.includes("function") || normalized.includes("method")) return "function";
  if (normalized.includes("keyword")) return "keyword";
  if (normalized.includes("expression") || normalized.includes("value")) return "any";
  return "any";
}

function unknownSignature() {
  return { status: "unknown", forms: [] };
}

function field(text, name) {
  return text.match(new RegExp(`\\| \\*\\*${name}\\*\\* \\|\\s*([^|]+)\\|`, "i"))?.[1]?.trim() ?? "";
}

function containsName(line, name) {
  return new RegExp(`(?:^|\\s)${name}(?:\\s|\\(|$)`, "i").test(line);
}


export { arrayAggregateSignature, arrayCountSignature, arrayFindSignature, bitCommandSignature, characterFindSignature, colorCommandSignature, commandAndExpressionSignature, commandExpressionSignature, commandForm, commandSignature, csvStatusSignature, csvStringSignature, dataCellSignature, enumNameSignature, expressionForm, expressionSignature, form, inferredMode, inferredType, inputSignature, namedColorCommandSignature, optionalCommandSignature, parameter, parametersOf, printColumnSignature, stringFindSignature, substringSignature, unknownSignature, valueType, xmlAddSignature, xmlGetSignature, xmlRemoveSignature, xmlReplaceSignature, xmlSetSignature };
