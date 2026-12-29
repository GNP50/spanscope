/**
 * Rewrites a module so that its named functions are traced.
 *
 * Text is only inserted, never a line break: lines in error messages and in the profile stay
 * where they were.
 */

import { type AnyNode, type Function as FunctionNode, parse, type Program } from "acorn";

/** What the inserted code calls. */
export const HELPER = "__spanscope";

export interface Found {
  name: string;
  line: number;
}

type Insertion = [at: number, text: string];

/** Returns the new text, or none if there is nothing to trace. `register` numbers a function. */
export function instrument(
  source: string,
  isModule: boolean,
  register: (found: Found) => number,
): string | undefined {
  const program = parse(source, {
    ecmaVersion: "latest",
    sourceType: isModule ? "module" : "script",
    allowHashBang: true,
    allowReturnOutsideFunction: !isModule,
    locations: true,
  });
  const insertions: Insertion[] = [];
  new Visitor(source, insertions, register).block(program);
  if (!insertions.length) {
    return undefined;
  }
  // Those at one place stay in the order in which they were found.
  insertions.sort((a, b) => a[0] - b[0]);
  let text = "";
  let end = 0;
  for (const [at, added] of insertions) {
    text += source.slice(end, at) + added;
    end = at;
  }
  return text + source.slice(end);
}

type Scope = Program | Extract<AnyNode, { type: "BlockStatement" }>;
type Class = Extract<AnyNode, { type: "ClassDeclaration" | "ClassExpression" }>;
type Literal = Extract<AnyNode, { type: "ObjectExpression" }>;

class Visitor {
  constructor(
    readonly source: string,
    readonly insertions: Insertion[],
    readonly register: (found: Found) => number,
  ) {}

  #number(name: string, node: AnyNode): number {
    return this.register({ name, line: node.loc?.start.line ?? 0 });
  }

  /** Functions declared in a block can be called from its first statement on. */
  block(node: Scope): void {
    let start = node.type === "Program" ? -1 : node.start + 1;
    for (const statement of node.body) {
      if (statement.type !== "ExpressionStatement" || !statement.directive) {
        if (start < 0) {
          start = statement.start;
        }
        break;
      }
      start = statement.end;
    }
    let text = "";
    for (const statement of node.body) {
      const isExport =
        statement.type === "ExportNamedDeclaration" ||
        statement.type === "ExportDefaultDeclaration";
      const declared = isExport ? statement.declaration : statement;
      if (declared?.type === "FunctionDeclaration" && declared.id && !this.#isClass(declared)) {
        const { name } = declared.id;
        text += `${name}=${HELPER}.f(${this.#number(name, declared)},${name});`;
      }
    }
    if (text) {
      // Before it there may be a directive without a semicolon.
      this.insertions.push([start, `;${text}`]);
    }
    for (const statement of node.body) {
      this.visit(statement);
    }
  }

  /** Functions that are called with `new` compare their objects with themselves. */
  #isClass(node: FunctionNode): boolean {
    const text = this.source.slice(node.start, node.end);
    const name = node.id?.name ?? "";
    return text.includes("new.target") || (/^[A-Z]/.test(name) && /\bthis\b/.test(text));
  }

  /** `value` becomes `helper(number, value)`. */
  #wrap(value: AnyNode, name: string): void {
    const isFunction =
      value.type === "ArrowFunctionExpression" ||
      (value.type === "FunctionExpression" && !this.#isClass(value));
    if (isFunction) {
      this.insertions.push([value.start, `${HELPER}.f(${this.#number(name, value)},`]);
      this.visit(value);
      this.insertions.push([value.end, `,${JSON.stringify(name.split(".").at(-1))})`]);
    } else {
      this.visit(value);
    }
  }

  #class(node: Class): void {
    const name = node.id?.name ?? "class";
    const methods: string[] = [];
    for (const member of node.body.body) {
      if (
        member.type === "MethodDefinition" &&
        member.kind === "method" &&
        !member.computed &&
        member.key.type === "Identifier"
      ) {
        const key = member.key.name;
        const number = this.#number(`${name}.${key}`, member);
        methods.push(`[${number},${JSON.stringify(key)},${member.static}]`);
      }
    }
    if (methods.length) {
      const text = `static{${HELPER}.c(this,[${methods.join()}])}`;
      this.insertions.push([node.body.start + 1, text]);
    }
    if (node.superClass) {
      this.visit(node.superClass);
    }
    for (const member of node.body.body) {
      if (member.type === "PropertyDefinition" && member.value && !member.computed) {
        const key = this.source.slice(member.key.start, member.key.end);
        this.#wrap(member.value, `${name}.${key}`);
      } else {
        this.visit(member);
      }
    }
  }

  #literal(node: Literal): void {
    const methods: string[] = [];
    for (const property of node.properties) {
      if (property.type !== "Property" || property.computed || property.key.type !== "Identifier") {
        continue;
      }
      if (property.method && property.key.name !== "__proto__") {
        const { name } = property.key;
        methods.push(`[${this.#number(name, property)},${JSON.stringify(name)}]`);
      }
    }
    if (methods.length) {
      this.insertions.push([node.start, `${HELPER}.o(`]);
    }
    for (const property of node.properties) {
      if (
        property.type === "Property" &&
        property.kind === "init" &&
        !property.method &&
        !property.computed &&
        !property.shorthand &&
        property.key.type === "Identifier"
      ) {
        this.#wrap(property.value, property.key.name);
      } else {
        this.visit(property);
      }
    }
    if (methods.length) {
      this.insertions.push([node.end, `,[${methods.join()}])`]);
    }
  }

  visit(node: AnyNode): void {
    switch (node.type) {
      case "BlockStatement":
        this.block(node);
        return;
      case "ClassDeclaration":
      case "ClassExpression":
        this.#class(node);
        return;
      case "ObjectExpression":
        this.#literal(node);
        return;
      case "VariableDeclarator":
        if (node.id.type === "Identifier" && node.init) {
          this.#wrap(node.init, node.id.name);
          return;
        }
        break;
      case "AssignmentExpression":
        if (node.operator === "=" && node.left.type !== "ObjectPattern") {
          const target = this.source.slice(node.left.start, node.left.end);
          const isName = /^[\w$.]{1,80}$/.test(target);
          this.visit(node.left);
          const name = target.replace(/^(this|(module\.)?exports)\./, "").replace(".prototype.", ".");
          this.#wrap(node.right, isName ? name : "function");
          return;
        }
        break;
      default:
    }
    for (const value of Object.values(node) as unknown[]) {
      for (const child of Array.isArray(value) ? (value as unknown[]) : [value]) {
        if (child && typeof child === "object" && "type" in child && "start" in child) {
          this.visit(child as AnyNode);
        }
      }
    }
  }
}
