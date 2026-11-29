// fib.go -- the Go twin of fib.ae: the depth comes from argv (default 40), so
// the compiler cannot fold the whole computation away.
package main

import (
	"fmt"
	"os"
	"strconv"
)

func fib(n int64) int64 {
	if n < 2 {
		return n
	}
	return fib(n-1) + fib(n-2)
}

func main() {
	depth := int64(40)
	if len(os.Args) > 1 {
		if parsed, err := strconv.ParseInt(os.Args[1], 10, 64); err == nil {
			depth = parsed
		}
	}
	fmt.Println(fib(depth))
}
