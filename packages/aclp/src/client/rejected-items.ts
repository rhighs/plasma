import {
  idSchema,
  itemSchema,
  itemScopeAuthorized,
  itemMapping,
  type ContextReceipt,
  type ResolveInput,
} from "../protocol/index.ts";

export function rejectedItems(
  value: unknown,
  request: ResolveInput,
): ContextReceipt["items"] {
  if (
    value === null ||
    typeof value !== "object" ||
    !("items" in value) ||
    !Array.isArray(value.items)
  ) {
    return [];
  }

  return value.items.map((item: unknown, responseIndex: number) => {
    const id = idSchema.safeParse(
      item !== null && typeof item === "object" && "id" in item
        ? item.id
        : undefined,
    );
    const parsed = itemSchema.safeParse(item);

    return {
      ...(id.success ? { id: id.data } : {}),
      responseIndex,
      status: "rejected",
      reason:
        parsed.success &&
        !itemScopeAuthorized(itemMapping.fromWire(parsed.data).scope, request)
          ? "scope"
          : "invalid",
    };
  });
}
