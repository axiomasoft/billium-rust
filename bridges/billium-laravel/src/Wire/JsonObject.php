<?php

declare(strict_types=1);

namespace Billium\Laravel\Wire;

use Accredify\JsonCanonicalize\JCS;
use UnexpectedValueException;

/** @internal */
final readonly class JsonObject
{
    /** @param array<string, mixed> $fields */
    private function __construct(private array $fields) {}

    public static function fromCanonicalJson(string $bytes): self
    {
        if ((new JCS)->canonicalize($bytes) !== $bytes) {
            throw new UnexpectedValueException('Expected canonical Billium JSON.');
        }

        return self::fromValue(json_decode($bytes, flags: JSON_THROW_ON_ERROR));
    }

    private static function fromValue(mixed $value): self
    {
        if (!$value instanceof \stdClass) {
            throw new UnexpectedValueException('Expected a Billium JSON object.');
        }

        return new self(get_object_vars($value));
    }

    public function object(string $name): self
    {
        return self::fromValue($this->fields[$name] ?? null);
    }

    public function optionalObject(string $name): ?self
    {
        return isset($this->fields[$name]) ? $this->object($name) : null;
    }

    public function string(string $name): string
    {
        return $this->optionalString($name) ?? throw new UnexpectedValueException("Missing Billium field {$name}.");
    }

    public function optionalString(string $name): ?string
    {
        $value = $this->fields[$name] ?? null;
        if ($value !== null && !is_string($value)) {
            throw new UnexpectedValueException("Invalid Billium string field {$name}.");
        }

        return $value;
    }

    public function integer(string $name): int
    {
        $value = $this->fields[$name] ?? null;
        if (!is_int($value) || $value < -9007199254740991 || $value > 9007199254740991) {
            throw new UnexpectedValueException("Invalid Billium integer field {$name}.");
        }

        return $value;
    }

    public function boolean(string $name): bool
    {
        $value = $this->fields[$name] ?? null;
        if (!is_bool($value)) {
            throw new UnexpectedValueException("Invalid Billium boolean field {$name}.");
        }

        return $value;
    }

    public function expect(string $name, string $expected): void
    {
        if ($this->string($name) !== $expected) {
            throw new UnexpectedValueException("Unexpected Billium field {$name}.");
        }
    }

    /** @return array<string, mixed> */
    public function fields(): array
    {
        return $this->fields;
    }
}
