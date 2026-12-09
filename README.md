# Billium

Модульная система операционного биллинга на Rust с PostgreSQL и тонким клиентом для Laravel. Репозиторий находится на этапе переноса. Начать можно с проверяемого снимка контрактов и первой карточки Cargo workspace.

- [План разработки, оценки и выбор состава установки](plan/README.md)
- [Устройство ядра и точки расширения](plan/specs/09-clean-hexagonal-and-shared-primitives.md)
- [Миграция действующего Laravel-приложения](plan/migration-from-php.md)
- [Подключение AiFina](plan/aifina-integration.md)
- [Статус реализации](PROGRESS.md)

Из корня репозитория проверить поставленные схемы, каталоги и OpenAPI можно командой `python3 tools/bin/check-contract-reference.py`. Достаточно Python 3 и стандартной библиотеки.
